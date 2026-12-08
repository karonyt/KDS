//! 生成で使うブロックの表（Java の名前と状態 → 番号）。番号は u16。統合版の名前・状態への置き換えは bedrock.rs。

use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct JState {
    pub name: String,
    /// 名前順の (キー, 値)
    pub props: Vec<(String, String)>,
}

pub const AIR: u16 = 0;
pub const STONE: u16 = 1;
pub const WATER: u16 = 2;
pub const LAVA: u16 = 3;

#[derive(Clone)]
pub struct BlockReg {
    pub list: Vec<JState>,
    map: HashMap<JState, u16>,
}

impl Default for BlockReg {
    fn default() -> Self {
        Self::new()
    }
}

impl BlockReg {
    pub fn new() -> Self {
        let mut r = BlockReg { list: vec![], map: HashMap::new() };
        r.id("minecraft:air", &[]);
        r.id("minecraft:stone", &[]);
        r.id("minecraft:water", &[("level", "0")]);
        r.id("minecraft:lava", &[("level", "0")]);
        r
    }

    pub fn id(&mut self, name: &str, props: &[(&str, &str)]) -> u16 {
        let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        let mut props: Vec<(String, String)> = props.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        props.sort();
        let s = JState { name, props };
        if let Some(&i) = self.map.get(&s) {
            return i;
        }
        self.list.push(s.clone());
        let i = (self.list.len() - 1) as u16;
        self.map.insert(s, i);
        i
    }

    /// {"Name": .., "Properties": {..}} から
    pub fn from_json(&mut self, v: &Value) -> u16 {
        if let Some(s) = v.as_str() {
            return self.id(s, &[]);
        }
        let name = v["Name"].as_str().or(v["id"].as_str()).unwrap_or("minecraft:air");
        let props: Vec<(String, String)> = v
            .get("Properties")
            .or(v.get("properties"))
            .and_then(|p| p.as_object())
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))).collect())
            .unwrap_or_default();
        let pr: Vec<(&str, &str)> = props.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        self.id(name, &pr)
    }

    pub fn get(&self, i: u16) -> &JState {
        &self.list[i as usize]
    }

    pub fn name(&self, i: u16) -> &str {
        &self.list[i as usize].name
    }

    /// 同じ名前で、1 つの状態だけ変えたもの（無ければ足す）
    pub fn with(&mut self, i: u16, key: &str, val: &str) -> u16 {
        let s = self.list[i as usize].clone();
        let mut props: Vec<(String, String)> = s.props.into_iter().filter(|(k, _)| k != key).collect();
        props.push((key.to_string(), val.to_string()));
        let pr: Vec<(&str, &str)> = props.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        self.id(&s.name, &pr)
    }

    pub fn prop(&self, i: u16, key: &str) -> Option<&str> {
        self.list[i as usize].props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn find_name(&self, name: &str) -> Option<u16> {
        self.list.iter().position(|s| s.name == name).map(|i| i as u16)
    }
}
