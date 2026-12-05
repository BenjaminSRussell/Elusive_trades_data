//! Phase 1: fan a query out to all vendor adapters and save consolidated results.
use crate::base::Adapter;
use crate::util::*;
use crate::vendors::{Vendor, VendorApi};
use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub struct Orchestrator {
    pub output_dir: PathBuf,
    pub apis: Vec<(String, Box<dyn Adapter>)>,
}

impl Orchestrator {
    pub fn new(output_dir: impl AsRef<Path>) -> Result<Self> {
        let output_dir = output_dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&output_dir)?;
        let mut apis: Vec<(String, Box<dyn Adapter>)> = Vec::new();
        for v in Vendor::ALL {
            apis.push((
                v.name().to_string(),
                Box::new(VendorApi::new(v, &output_dir)?),
            ));
        }
        Ok(Self { output_dir, apis })
    }

    pub fn add_api(&mut self, name: &str, adapter: Box<dyn Adapter>) {
        if let Some(slot) = self.apis.iter_mut().find(|(n, _)| n == name) {
            slot.1 = adapter;
        } else {
            self.apis.push((name.to_string(), adapter));
        }
    }

    fn names(&self) -> Vec<Value> {
        self.apis.iter().map(|(n, _)| json!(n)).collect()
    }

    fn fan_out(
        &self,
        call: impl Fn(&dyn Adapter) -> Result<Value>,
        key_out: &mut Map<String, Value>,
    ) {
        for (name, a) in &self.apis {
            let entry = match call(a.as_ref()) {
                Ok(d) => json!({"status": "success", "data": d}),
                Err(e) => json!({"status": "error", "error": e.to_string()}),
            };
            key_out.insert(name.clone(), entry);
        }
    }

    pub fn search_all_apis(&self, part_number: &str) -> Result<Value> {
        let mut res = Map::new();
        self.fan_out(|a| a.search_by_part_number(part_number), &mut res);
        let out = json!({"part_number": part_number, "timestamp": iso_now(),
            "apis_queried": self.names(), "results": res});
        self.save_consolidated(&out, &format!("search_all_{part_number}"))?;
        Ok(out)
    }

    pub fn get_part_details_from_all(&self, part_number: &str) -> Result<Value> {
        let mut res = Map::new();
        self.fan_out(|a| a.get_part_details(part_number), &mut res);
        let out = json!({"part_number": part_number, "timestamp": iso_now(),
            "apis_queried": self.names(), "details": res});
        self.save_consolidated(&out, &format!("details_all_{part_number}"))?;
        Ok(out)
    }

    pub fn search_by_model_all_apis(&self, model: &str) -> Result<Value> {
        let mut res = Map::new();
        self.fan_out(|a| a.search_by_model(model), &mut res);
        let out = json!({"model_number": model, "timestamp": iso_now(),
            "apis_queried": self.names(), "results": res});
        self.save_consolidated(&out, &format!("model_all_{model}"))?;
        Ok(out)
    }

    pub fn search_specific_apis(&self, part_number: &str, names: &[String]) -> Value {
        let mut res = Map::new();
        for n in names {
            match self.apis.iter().find(|(k, _)| k == n) {
                None => {
                    res.insert(
                        n.clone(),
                        json!({"status":"error","error":format!("API '{n}' not available")}),
                    );
                }
                Some((_, a)) => {
                    let e = match a.search_by_part_number(part_number) {
                        Ok(d) => json!({"status":"success","data":d}),
                        Err(e) => json!({"status":"error","error":e.to_string()}),
                    };
                    res.insert(n.clone(), e);
                }
            }
        }
        json!({"part_number": part_number, "timestamp": iso_now(), "apis_queried": names, "results": res})
    }

    pub fn get_api_info(&self) -> Value {
        let mut apis = Map::new();
        for (n, a) in &self.apis {
            apis.insert(n.clone(), a.api_info());
        }
        json!({"total_apis": self.apis.len(), "apis": apis})
    }

    fn save_consolidated(&self, data: &Value, filename: &str) -> Result<PathBuf> {
        let dir = self.output_dir.join("consolidated");
        std::fs::create_dir_all(&dir)?;
        let safe = sanitize_part_token(filename);
        let path = dir.join(format!("{safe}_{}.json", ts_now()));
        if path.parent() != Some(dir.as_path()) {
            bail!("Refusing to write outside consolidated dir: {filename:?}");
        }
        write_json(&path, data)?;
        Ok(path)
    }
}
