//! `rename_all` rules (the serde set) and identifier case conversion.

/// Splits an identifier into lowercase words: `jobLevel`, `job_level`, `JobLevel` and `job-level`
/// all give `["job", "level"]`. Acronyms stay together (`HTTPServer` gives `["http", "server"]`).
pub fn words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' || c == '-' || c == ' ' {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if c.is_uppercase() && !cur.is_empty() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower) {
                words.push(std::mem::take(&mut cur));
            }
        }
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn capitalize(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

pub fn to_snake(s: &str) -> String {
    let lead = if s.starts_with('_') { "_" } else { "" };
    format!("{lead}{}", words(s).join("_"))
}

pub fn to_pascal(s: &str) -> String {
    let lead = if s.starts_with('_') { "_" } else { "" };
    format!(
        "{lead}{}",
        words(s).iter().map(|w| capitalize(w)).collect::<String>()
    )
}

pub fn to_camel(s: &str) -> String {
    let words = words(s);
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        if i == 0 {
            out.push_str(w)
        } else {
            out.push_str(&capitalize(w))
        }
    }
    out
}

/// A `rename_all` rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameRule {
    Lower,
    Upper,
    Pascal,
    Camel,
    Snake,
    ScreamingSnake,
    Kebab,
    ScreamingKebab,
}

impl RenameRule {
    pub const ALL: [&'static str; 8] = [
        "lowercase",
        "UPPERCASE",
        "PascalCase",
        "camelCase",
        "snake_case",
        "SCREAMING_SNAKE_CASE",
        "kebab-case",
        "SCREAMING-KEBAB-CASE",
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "lowercase" => Self::Lower,
            "UPPERCASE" => Self::Upper,
            "PascalCase" => Self::Pascal,
            "camelCase" => Self::Camel,
            "snake_case" => Self::Snake,
            "SCREAMING_SNAKE_CASE" => Self::ScreamingSnake,
            "kebab-case" => Self::Kebab,
            "SCREAMING-KEBAB-CASE" => Self::ScreamingKebab,
            _ => return None,
        })
    }

    /// Applies the rule to a Rust identifier (a field in `snake_case` or a variant in `PascalCase`).
    pub fn apply(self, ident: &str) -> String {
        let ident = ident.strip_prefix("r#").unwrap_or(ident);
        match self {
            Self::Lower => words(ident).concat(),
            Self::Upper => words(ident).concat().to_uppercase(),
            Self::Pascal => to_pascal(ident),
            Self::Camel => to_camel(ident),
            Self::Snake => words(ident).join("_"),
            Self::ScreamingSnake => words(ident).join("_").to_uppercase(),
            Self::Kebab => words(ident).join("-"),
            Self::ScreamingKebab => words(ident).join("-").to_uppercase(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(words("jobLevel"), ["job", "level"]);
        assert_eq!(words("HTTPServer"), ["http", "server"]);
        assert_eq!(words("source_ip"), ["source", "ip"]);
        assert_eq!(RenameRule::Camel.apply("source_ip"), "sourceIp");
        assert_eq!(RenameRule::Lower.apply("Public"), "public");
        assert_eq!(RenameRule::Kebab.apply("EnterprisePlan"), "enterprise-plan");
        assert_eq!(RenameRule::ScreamingSnake.apply("job_level"), "JOB_LEVEL");
        assert_eq!(RenameRule::Pascal.apply("job_level"), "JobLevel");
        assert_eq!(to_snake("PhotoApp"), "photo_app");
        assert_eq!(to_pascal("viewPhoto"), "ViewPhoto");
    }
}
