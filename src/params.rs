//! Parameters of a request to Reddit, in the order they were first given.
use crate::js::encode_form;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Params(Vec<(String, String)>);

impl Params {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, name: &str, value: impl Into<String>) -> Self {
        self.set(name, value);
        self
    }

    /// Sets a parameter, in its place when it's there already.
    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        match self.0.iter_mut().find(|(known, _)| known == name) {
            Some((_, known)) => *known = value.into(),
            None => self.0.push((name.to_string(), value.into())),
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    pub fn without(mut self, name: &str) -> Self {
        self.0.retain(|(known, _)| known != name);
        self
    }

    /// These parameters, with `others` set over them.
    pub fn merge(mut self, others: &Params) -> Self {
        for (name, value) in &others.0 {
            self.set(name, value);
        }
        self
    }

    pub fn encode(&self) -> String {
        encode_form(self.0.iter().map(|(name, value)| (name, value)))
    }
}

impl<const N: usize> From<[(&str, &str); N]> for Params {
    fn from(pairs: [(&str, &str); N]) -> Self {
        pairs.into_iter().fold(Self::new(), |params, (name, value)| params.with(name, value))
    }
}
