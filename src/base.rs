//! Shared adapter machinery: rate limiter, stamping, mock fixtures, response persistence.
use crate::util::*;
use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FIXTURES: [(&str, &str); 4] = [
    (
        "carrier",
        include_str!("../fixtures/vendor_mocks/carrier.json"),
    ),
    (
        "ferguson",
        include_str!("../fixtures/vendor_mocks/ferguson.json"),
    ),
    (
        "goodman",
        include_str!("../fixtures/vendor_mocks/goodman.json"),
    ),
    (
        "johnstone",
        include_str!("../fixtures/vendor_mocks/johnstone.json"),
    ),
];

/// Per-adapter RPM limiter with 429 exponential backoff.
pub struct RateLimiter {
    pub rpm: f64,
    pub min_interval: f64,
    pub max_retries: u32,
    last: Mutex<Option<Instant>>,
    /// Sleep function (overridable in tests).
    pub sleep: Box<dyn Fn(Duration) + Send + Sync>,
}

impl RateLimiter {
    pub fn new(requests_per_minute: Option<f64>, max_retries: u32) -> Self {
        let env_rpm = std::env::var("VENDOR_RPM")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let name = std::env::var("VENDOR_NAME")
                    .unwrap_or_default()
                    .to_uppercase();
                std::env::var(format!("VENDOR_RPM_{name}"))
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .and_then(|s| s.trim().parse::<f64>().ok());
        let rpm = requests_per_minute
            .filter(|r| *r != 0.0)
            .or(env_rpm.filter(|r| *r != 0.0))
            .unwrap_or(30.0);
        let max_retries = std::env::var("VENDOR_MAX_RETRIES")
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(max_retries);
        Self {
            rpm,
            min_interval: if rpm > 0.0 { 60.0 / rpm } else { 0.0 },
            max_retries,
            last: Mutex::new(None),
            sleep: Box::new(std::thread::sleep),
        }
    }

    /// Block until under RPM; return seconds slept.
    pub fn wait_turn(&self) -> f64 {
        let mut last = self.last.lock().unwrap();
        let mut slept = 0.0;
        if let Some(prev) = *last {
            let earliest = prev + Duration::from_secs_f64(self.min_interval);
            let now = Instant::now();
            if now < earliest {
                let d = earliest - now;
                (self.sleep)(d);
                slept = d.as_secs_f64();
            }
        }
        *last = Some(Instant::now());
        slept
    }

    /// Call `f` after `wait_turn`; retry on HTTP 429 with doubling backoff (max 60s).
    pub fn request_with_retry<T>(&self, mut f: impl FnMut() -> (u16, T)) -> T {
        let mut delay = 1.0f64;
        let mut last = None;
        for attempt in 0..=self.max_retries {
            self.wait_turn();
            let (status, v) = f();
            if status != 429 {
                return v;
            }
            last = Some(v);
            if attempt >= self.max_retries {
                break;
            }
            (self.sleep)(Duration::from_secs_f64(delay));
            delay = (delay * 2.0).min(60.0);
        }
        last.expect("at least one attempt")
    }
}

/// Behaviour every vendor adapter provides.
pub trait Adapter: Send + Sync {
    fn api_name(&self) -> &str;
    fn search_by_part_number(&self, part_number: &str) -> Result<Value>;
    fn search_by_model(&self, model_number: &str) -> Result<Value>;
    fn get_part_details(&self, part_id: &str) -> Result<Value>;
    fn get_available_endpoints(&self) -> Vec<String>;
    fn api_info(&self) -> Value;
    /// Downcast hook for vendor-specific extras (xref, category).
    fn as_vendor(&self) -> Option<&crate::vendors::VendorApi> {
        None
    }
}

/// State shared by all adapters (output dir, session timestamp, limiter).
pub struct Base {
    pub api_name: String,
    pub output_dir: PathBuf,
    pub api_output_dir: PathBuf,
    pub session_timestamp: String,
    pub rate_limiter: RateLimiter,
}

impl Base {
    pub fn new(api_name: &str, output_dir: impl AsRef<Path>) -> Result<Self> {
        let output_dir = output_dir.as_ref().to_path_buf();
        let session_timestamp = ts_now();
        let api_output_dir = output_dir.join(api_name).join(&session_timestamp);
        std::fs::create_dir_all(&api_output_dir)?;
        let env_key = format!("VENDOR_RPM_{}", api_name.to_uppercase());
        let rpm = std::env::var(&env_key)
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("VENDOR_RPM").ok().filter(|s| !s.is_empty()))
            .and_then(|s| s.trim().parse::<f64>().ok());
        Ok(Self {
            api_name: api_name.to_string(),
            output_dir,
            api_output_dir,
            session_timestamp,
            rate_limiter: RateLimiter::new(rpm, 3),
        })
    }

    /// `mock` or `live` from ACQUISITION_MODE (default mock).
    pub fn acquisition_mode(&self) -> String {
        let m = std::env::var("ACQUISITION_MODE")
            .unwrap_or_else(|_| "mock".into())
            .trim()
            .to_lowercase();
        if m == "mock" || m == "live" {
            m
        } else {
            "mock".into()
        }
    }

    /// Attach `source` and `fetched_at` if missing.
    pub fn stamp(&self, payload: Value) -> Value {
        let mut out = match payload {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        if !out.contains_key("source") {
            out.insert("source".into(), json!(self.acquisition_mode()));
        }
        if !out.contains_key("fetched_at") {
            out.insert("fetched_at".into(), json!(utc_now_z()));
        }
        Value::Object(out)
    }

    pub fn load_mock_catalog(&self) -> Map<String, Value> {
        if let Ok(dir) = std::env::var("HVAC_FIXTURE_DIR") {
            let p = Path::new(&dir).join(format!("{}.json", self.api_name));
            return match std::fs::read_to_string(p) {
                Ok(s) => match serde_json::from_str::<Value>(&s) {
                    Ok(Value::Object(m)) => m,
                    _ => Map::new(),
                },
                Err(_) => Map::new(),
            };
        }
        FIXTURES
            .iter()
            .find(|(n, _)| *n == self.api_name)
            .and_then(|(_, s)| serde_json::from_str::<Value>(s).ok())
            .and_then(|v| {
                if let Value::Object(m) = v {
                    Some(m)
                } else {
                    None
                }
            })
            .unwrap_or_default()
    }

    /// Fixture row if found, else `not_found` — never invents unknown parts.
    pub fn mock_part_lookup(&self, part_number: &str, kind_part: bool) -> Value {
        let key = part_number.trim();
        let catalog = self.load_mock_catalog();
        match catalog.get(key) {
            None => {
                let k = if kind_part {
                    "part_number"
                } else {
                    "model_number"
                };
                self.stamp(
                    json!({"api": self.api_name, k: key, "status": "not_found", "data": null}),
                )
            }
            Some(row) => {
                let mut data = Map::new();
                data.insert("part_number".into(), json!(key));
                if let Value::Object(r) = row {
                    for (k, v) in r {
                        data.insert(k.clone(), v.clone());
                    }
                }
                self.stamp(json!({"api": self.api_name, "part_number": key, "status": "found", "data": Value::Object(data)}))
            }
        }
    }

    pub fn save_response(&self, data: &Value, filename: &str) -> Result<PathBuf> {
        let safe = sanitize_part_token(filename);
        let filepath = self.api_output_dir.join(format!("{safe}.json"));
        let base = std::fs::canonicalize(&self.api_output_dir)?;
        let parent = std::fs::canonicalize(filepath.parent().unwrap())?;
        if !parent.starts_with(&base) {
            bail!("Refusing to write outside API output dir: {filename:?}");
        }
        write_json(&filepath, &self.stamp(data.clone()))?;
        Ok(filepath)
    }

    pub fn load_response(&self, filename: &str) -> Result<Option<Value>> {
        let p = self.api_output_dir.join(format!("{filename}.json"));
        if !p.exists() {
            return Ok(None);
        }
        Ok(Some(serde_json::from_str(&std::fs::read_to_string(p)?)?))
    }

    pub fn api_info(&self, endpoints: Vec<String>) -> Value {
        json!({
            "name": self.api_name,
            "output_dir": self.api_output_dir.to_string_lossy(),
            "session_timestamp": self.session_timestamp,
            "endpoints": endpoints,
        })
    }
}
