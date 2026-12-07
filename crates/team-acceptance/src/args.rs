//! `--name value` pairs, and nothing else.

pub struct Flags(Vec<(String, String)>);

/// Reads the pairs and refuses a name outside `known`, a repeated name and a
/// name with no value.
pub fn parse(args: &[String], known: &[&str]) -> Result<Flags, String> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let name = flag
            .strip_prefix("--")
            .filter(|name| known.contains(name))
            .ok_or_else(|| format!("unknown option {flag}"))?;
        let value = rest.next().ok_or_else(|| format!("{flag} needs a value"))?;
        if pairs.iter().any(|(seen, _)| seen == name) {
            return Err(format!("{flag} was given twice"));
        }
        pairs.push((name.to_owned(), value.clone()));
    }
    Ok(Flags(pairs))
}

impl Flags {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(seen, _)| seen == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn require(&self, name: &str) -> Result<&str, String> {
        self.get(name)
            .ok_or_else(|| format!("--{name} is required"))
    }

    pub fn number(&self, name: &str, default: u64) -> Result<u64, String> {
        match self.get(name) {
            None => Ok(default),
            Some(text) => text
                .parse::<u64>()
                .map_err(|_| format!("--{name} needs a whole number")),
        }
    }
}
