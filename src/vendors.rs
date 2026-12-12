//! Goodman, Carrier, Johnstone and Ferguson adapters (fixture-backed; Goodman has a live GET path).
use crate::base::{Adapter, Base};
use anyhow::Result;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Goodman,
    Carrier,
    Johnstone,
    Ferguson,
}

impl Vendor {
    pub const ALL: [Vendor; 4] = [
        Vendor::Goodman,
        Vendor::Carrier,
        Vendor::Johnstone,
        Vendor::Ferguson,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Vendor::Goodman => "goodman",
            Vendor::Carrier => "carrier",
            Vendor::Johnstone => "johnstone",
            Vendor::Ferguson => "ferguson",
        }
    }
    pub fn base_url(self) -> &'static str {
        match self {
            Vendor::Goodman => "https://api.goodmanmfg.com",
            Vendor::Carrier => "https://api.carrier.com",
            Vendor::Johnstone => "https://api.johnstonesupply.com",
            Vendor::Ferguson => "https://api.ferguson.com",
        }
    }
}

pub struct VendorApi {
    pub vendor: Vendor,
    pub base: Base,
    pub timeout: u64,
    /// Live API base URL (default per vendor; `HVAC_<VENDOR>_BASE_URL` overrides).
    pub base_url: String,
}

impl VendorApi {
    pub fn new(vendor: Vendor, output_dir: impl AsRef<Path>) -> Result<Self> {
        let base_url = std::env::var(format!("HVAC_{}_BASE_URL", vendor.name().to_uppercase()))
            .unwrap_or_else(|_| vendor.base_url().to_string());
        Ok(Self {
            vendor,
            base: Base::new(vendor.name(), output_dir)?,
            timeout: 30,
            base_url,
        })
    }

    fn save(&self, v: &Value, name: String) -> Result<()> {
        self.base.save_response(v, &name)?;
        Ok(())
    }

    fn live_goodman(&self, part_number: &str) -> Result<Value> {
        let b = &self.base;
        let client = reqwest::blocking::Client::builder()
            .user_agent("HVAC-Parts-Search/1.0")
            .timeout(std::time::Duration::from_secs(self.timeout))
            .build()?;
        let url = format!("{}/parts/search", self.base_url);
        let resp = client
            .get(&url)
            .query(&[("partNumber", part_number)])
            .header("Accept", "application/json")
            .send();
        let fail = |err: String| {
            b.stamp(json!({"api":"goodman","part_number":part_number,"status":"not_found","error":err,"data":null}))
        };
        let resp = match resp {
            Ok(r) => r,
            Err(e) => return Ok(fail(e.to_string())),
        };
        if resp.status().as_u16() == 404 {
            return Ok(b.stamp(
                json!({"api":"goodman","part_number":part_number,"status":"not_found","data":null}),
            ));
        }
        if let Err(e) = resp.error_for_status_ref() {
            return Ok(fail(e.to_string()));
        }
        match resp.json::<Value>() {
            Ok(Value::Object(mut m)) => {
                let status = m.get("status").cloned().unwrap_or(json!("found"));
                m.insert("api".into(), json!("goodman"));
                m.insert("status".into(), status);
                Ok(b.stamp(Value::Object(m)))
            }
            Ok(other) => Ok(b.stamp(
                json!({"api":"goodman","part_number":part_number,"status":"found","data":other}),
            )),
            Err(e) => Ok(fail(e.to_string())),
        }
    }

    /// Goodman only: cross references from other manufacturers.
    pub fn search_cross_references(&self, part_number: &str) -> Result<Value> {
        let d = json!({"api":"goodman","source_part":part_number,"cross_references":[
            {"manufacturer":"Carrier","part_number":"P291-4053RS","equivalency":"exact"},
            {"manufacturer":"Trane","part_number":"CAP050450440RU","equivalency":"equivalent"}]});
        self.save(&d, format!("xref_{part_number}"))?;
        Ok(d)
    }

    /// Johnstone only: browse a category.
    pub fn search_by_category(&self, category: &str) -> Result<Value> {
        let d = json!({"api":"johnstone","category":category,"status":"found","data":{
            "category_name":category,
            "subcategories":["Run Capacitors","Start Capacitors","Dual Capacitors"],
            "featured_parts":[]}});
        self.save(&d, format!("category_{category}"))?;
        Ok(d)
    }
}

impl Adapter for VendorApi {
    fn api_name(&self) -> &str {
        &self.base.api_name
    }

    fn search_by_part_number(&self, part_number: &str) -> Result<Value> {
        let b = &self.base;
        let result = if b.acquisition_mode() == "mock" {
            b.mock_part_lookup(part_number, true)
        } else if self.vendor == Vendor::Goodman {
            self.live_goodman(part_number)?
        } else {
            // Live endpoints not wired yet — keep fixture lookup.
            let mut r = b.mock_part_lookup(part_number, true);
            let m = r.as_object_mut().unwrap();
            m.insert("source".into(), json!("mock"));
            m.insert("live_fallback".into(), json!(true));
            b.stamp(r)
        };
        self.save(&result, format!("part_{part_number}"))?;
        Ok(result)
    }

    fn search_by_model(&self, model: &str) -> Result<Value> {
        let data = match self.vendor {
            Vendor::Goodman => json!({"model":model,"description":"Air Handler","parts":[
                {"part_number":"0131M00008P","description":"Capacitor","quantity":1},
                {"part_number":"B1340021","description":"Blower Motor","quantity":1}]}),
            Vendor::Carrier => json!({"model":model,"description":"Furnace","parts":[
                {"part_number":"P291-4053RS","description":"Capacitor","quantity":1}]}),
            Vendor::Johnstone => json!({"model":model,"parts_list":[
                {"part_number":"0131M00008P","description":"Capacitor","price":24.99,"in_stock":true}]}),
            Vendor::Ferguson => json!({"model":model,"manufacturer":"Goodman","parts":[
                {"part_number":"0131M00008P","description":"Capacitor","price":24.99,"in_stock":true}]}),
        };
        let d = json!({"api":self.vendor.name(),"model_number":model,"status":"found","data":data});
        self.save(&d, format!("model_{model}"))?;
        Ok(d)
    }

    fn get_part_details(&self, id: &str) -> Result<Value> {
        let data = match self.vendor {
            Vendor::Goodman => {
                json!({"part_number":id,"full_description":"Dual Run Capacitor 40+5 MFD 440V",
                "manufacturer":"Goodman","category":"Electrical Components","subcategory":"Capacitors",
                "specifications":{"voltage":"440V","type":"Dual Run","mfd":"40+5","tolerance":"+/-6%"},
                "compatibility":["ARUF37C14","ARUF49C14","ASPT47D14"],
                "documents":[{"type":"datasheet","url":"https://example.com/datasheet.pdf"}],
                "cross_references":[{"manufacturer":"Carrier","part_number":"P291-4053RS"}],
                "status":"active",
                "lifecycle":{"introduced":"2015-01-01","discontinued":null,"replacement":null}})
            }
            Vendor::Carrier => {
                json!({"part_number":id,"full_description":"Run Capacitor 40+5 MFD 440V Oval",
                "manufacturer":"Carrier","category":"Electrical","subcategory":"Capacitors",
                "specifications":{"voltage":"440V","capacitance":"40+5 MFD","shape":"Oval","mounting":"Universal"},
                "applications":["Air Conditioners","Heat Pumps"],
                "cross_references":[{"manufacturer":"Goodman","part_number":"0131M00008P"}]})
            }
            Vendor::Johnstone => {
                json!({"part_number":id,"description":"Dual Round Capacitor 40+5 MFD 440V",
                "category":"Electrical Components","subcategory":"Capacitors","multiple_brands":true,
                "available_brands":["Goodman","Carrier","Mars","Turbo"],
                "specifications":{"voltage":"440V","capacitance":"40+5 MFD","shape":"Round","diameter":"2.5 inches","height":"5.5 inches"},
                "technical_data":{"temperature_range":"-40F to 185F","tolerance":"+/-6%","mounting":"Stud or Bracket"},
                "compatible_equipment":["Air Conditioners","Heat Pumps","Condensing Units"]})
            }
            Vendor::Ferguson => {
                json!({"part_number":id,"full_description":"Dual Run Capacitor, 40/5 MFD, 440V, Round",
                "category":"HVAC Controls & Accessories","subcategory":"Capacitors","brand":"Multiple Manufacturers",
                "specifications":{"voltage":"440V","capacitance":"40/5 MFD","tolerance":"+/-6%","shape":"Round","mounting":"Universal Bracket"},
                "documents":[{"type":"spec_sheet","url":"https://example.com/spec.pdf"},
                             {"type":"installation_guide","url":"https://example.com/install.pdf"}],
                "related_products":[{"part_number":"CAP-45-5-440","description":"Similar capacitor 45/5 MFD"}]})
            }
        };
        let d = json!({"api":self.vendor.name(),"part_id":id,"status":"found","data":data});
        self.save(&d, format!("details_{id}"))?;
        Ok(d)
    }

    fn get_available_endpoints(&self) -> Vec<String> {
        let mut v = vec![
            "search_by_part_number(part_number) - Search for a specific part",
            "search_by_model(model_number) - Find parts for an equipment model",
            "get_part_details(part_id) - Get detailed part information",
        ];
        match self.vendor {
            Vendor::Goodman => {
                v.push("search_cross_references(part_number) - Find cross-reference parts")
            }
            Vendor::Johnstone => v.push("search_by_category(category) - Browse parts by category"),
            _ => {}
        }
        v.into_iter().map(String::from).collect()
    }

    fn api_info(&self) -> Value {
        self.base.api_info(self.get_available_endpoints())
    }

    fn as_vendor(&self) -> Option<&VendorApi> {
        Some(self)
    }
}
