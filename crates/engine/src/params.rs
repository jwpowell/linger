//! IF11 parameter registry. Every subsystem registers the parameters that shape what is seen or
//! heard, with a type, a range, a unit and an owner. Edits are typed and range-checked, and every
//! edit goes through the change log so any state can be reproduced.

use std::collections::HashMap;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use crate::hash::StableHasher;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PValue {
    F32(f32),
    I32(i32),
    Bool(bool),
    #[expect(dead_code, reason = "no vector parameter is registered yet; wind and light directions will be")]
    Vec3([f32; 3]),
}

impl PValue {
    pub fn to_json(self) -> Value {
        match self {
            PValue::F32(v) => json!(v),
            PValue::I32(v) => json!(v),
            PValue::Bool(v) => json!(v),
            PValue::Vec3(v) => json!(v),
        }
    }
    fn type_name(self) -> &'static str {
        match self {
            PValue::F32(_) => "f32",
            PValue::I32(_) => "i32",
            PValue::Bool(_) => "bool",
            PValue::Vec3(_) => "vec3",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ParamDef {
    pub name: String,
    pub owner: &'static str,
    pub unit: &'static str,
    pub desc: &'static str,
    pub default: PValue,
    pub min: f64,
    pub max: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct ParamId(usize);

#[derive(Default)]
pub struct Params {
    defs: Vec<ParamDef>,
    values: Vec<PValue>,
    index: HashMap<String, usize>,
}

impl Params {
    pub fn register(
        &mut self,
        name: &str,
        owner: &'static str,
        default: PValue,
        range: (f64, f64),
        unit: &'static str,
        desc: &'static str,
    ) -> ParamId {
        assert!(!self.index.contains_key(name), "parameter {name} registered twice");
        let id = self.defs.len();
        self.defs.push(ParamDef { name: name.into(), owner, unit, desc, default, min: range.0, max: range.1 });
        self.values.push(default);
        self.index.insert(name.into(), id);
        ParamId(id)
    }

    pub fn f32(&self, id: ParamId) -> f32 {
        match self.values[id.0] {
            PValue::F32(v) => v,
            PValue::I32(v) => v as f32,
            PValue::Bool(v) => v as i32 as f32,
            PValue::Vec3(v) => v[0],
        }
    }
    pub fn i32(&self, id: ParamId) -> i32 {
        match self.values[id.0] {
            PValue::I32(v) => v,
            PValue::F32(v) => v as i32,
            PValue::Bool(v) => v as i32,
            PValue::Vec3(v) => v[0] as i32,
        }
    }
    pub fn bool(&self, id: ParamId) -> bool {
        matches!(self.values[id.0], PValue::Bool(true))
    }

    pub fn get(&self, name: &str) -> Option<PValue> {
        self.index.get(name).map(|&i| self.values[i])
    }

    /// Parse and validate a value for `name` without applying it.
    pub fn parse(&self, name: &str, v: &Value) -> Result<PValue> {
        let &i = self.index.get(name).ok_or_else(|| anyhow!("unknown parameter {name}"))?;
        let d = &self.defs[i];
        let num = |x: &Value| -> Result<f64> {
            x.as_f64()
                .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
                .ok_or_else(|| anyhow!("{name} expects a number"))
        };
        let check = |x: f64| -> Result<f64> {
            if x < d.min || x > d.max {
                bail!("{name} = {x} is outside its range [{}, {}]", d.min, d.max);
            }
            Ok(x)
        };
        Ok(match d.default {
            PValue::F32(_) => PValue::F32(check(num(v)?)? as f32),
            PValue::I32(_) => PValue::I32(check(num(v)?.round())? as i32),
            PValue::Bool(_) => PValue::Bool(match v {
                Value::Bool(b) => *b,
                Value::String(s) => matches!(s.as_str(), "true" | "1" | "on" | "yes"),
                Value::Number(n) => n.as_f64() != Some(0.0),
                _ => bail!("{name} expects a bool"),
            }),
            PValue::Vec3(_) => {
                let arr: Vec<f64> = match v {
                    Value::Array(a) => a.iter().map(num).collect::<Result<_>>()?,
                    Value::String(s) => s.split(',').map(|p| p.trim().parse::<f64>()).collect::<Result<_, _>>()?,
                    _ => bail!("{name} expects [x, y, z]"),
                };
                if arr.len() != 3 {
                    bail!("{name} expects 3 components");
                }
                PValue::Vec3([check(arr[0])? as f32, check(arr[1])? as f32, check(arr[2])? as f32])
            }
        })
    }

    pub fn set(&mut self, name: &str, v: PValue) -> Result<PValue> {
        let &i = self.index.get(name).ok_or_else(|| anyhow!("unknown parameter {name}"))?;
        let old = self.values[i];
        if old.type_name() != v.type_name() {
            bail!("{name} is {}, not {}", old.type_name(), v.type_name());
        }
        self.values[i] = v;
        Ok(old)
    }

    pub fn reset_all(&mut self) {
        for (i, d) in self.defs.iter().enumerate() {
            self.values[i] = d.default;
        }
    }

    pub fn list(&self, filter: &str) -> Value {
        let items: Vec<Value> = self
            .defs
            .iter()
            .zip(&self.values)
            .filter(|(d, _)| d.name.contains(filter) || d.owner.contains(filter))
            .map(|(d, v)| {
                json!({
                    "name": d.name, "owner": d.owner, "type": v.type_name(), "value": v.to_json(),
                    "default": d.default.to_json(), "min": d.min, "max": d.max, "unit": d.unit, "desc": d.desc,
                })
            })
            .collect();
        Value::Array(items)
    }

    pub fn snapshot(&self) -> Value {
        let mut m = serde_json::Map::new();
        for (d, v) in self.defs.iter().zip(&self.values) {
            m.insert(d.name.clone(), v.to_json());
        }
        Value::Object(m)
    }

    pub fn hash_into(&self, h: &mut StableHasher) {
        for (d, v) in self.defs.iter().zip(&self.values) {
            h.str(&d.name);
            match *v {
                PValue::F32(x) => h.f32(x),
                PValue::I32(x) => h.u64(x as u64),
                PValue::Bool(x) => h.u64(x as u64),
                PValue::Vec3(x) => x.iter().for_each(|c| h.f32(*c)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg() -> (Params, ParamId) {
        let mut p = Params::default();
        let id = p.register("a.speed", "test", PValue::F32(1.0), (0.0, 3.0), "m/s", "");
        p.register("a.on", "test", PValue::Bool(false), (0.0, 1.0), "", "");
        (p, id)
    }

    #[test]
    fn parse_checks_type_and_range() {
        let (p, _) = reg();
        assert_eq!(p.parse("a.speed", &json!(2.5)).unwrap(), PValue::F32(2.5));
        assert_eq!(p.parse("a.speed", &json!("1.5")).unwrap(), PValue::F32(1.5));
        assert!(p.parse("a.speed", &json!(4.0)).is_err());
        assert!(p.parse("a.missing", &json!(1)).is_err());
        assert_eq!(p.parse("a.on", &json!("on")).unwrap(), PValue::Bool(true));
    }

    #[test]
    fn set_and_reset_change_the_hash() {
        let (mut p, id) = reg();
        let h = |p: &Params| {
            let mut s = StableHasher::default();
            p.hash_into(&mut s);
            s.finish()
        };
        let h0 = h(&p);
        p.set("a.speed", PValue::F32(2.0)).unwrap();
        assert_eq!(p.f32(id), 2.0);
        assert_ne!(h(&p), h0);
        p.reset_all();
        assert_eq!(h(&p), h0);
    }
}
