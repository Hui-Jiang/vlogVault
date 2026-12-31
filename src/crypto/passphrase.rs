use std::collections::HashSet;
use std::fmt;

/// 口令由 9 个词组成。
pub const WORD_COUNT: usize = 9;
/// 口令拼接规则版本，写入 vault.meta 以保证升级兼容。
pub const SCHEME: &str = "9w-space-lower-utf8";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PassphraseError {
    WordCount(usize),
    EmptySlot(usize),
    WhitespaceInWord(usize),
}

impl fmt::Display for PassphraseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PassphraseError::WordCount(n) => write!(f, "口令必须正好包含 {} 个词（当前 {} 个）", WORD_COUNT, n),
            PassphraseError::EmptySlot(i) => write!(f, "第 {} 个词为空", i + 1),
            PassphraseError::WhitespaceInWord(i) => write!(f, "第 {} 个格只能填一个词（不能含空格）", i + 1),
        }
    }
}

impl std::error::Error for PassphraseError {}

/// 单词规范化：去首尾空白并转为小写。
pub fn normalize_word(raw: &str) -> String {
    raw.trim().to_lowercase()
}

pub fn validate_slot(index: usize, raw: &str) -> Result<String, PassphraseError> {
    let word = normalize_word(raw);
    if word.is_empty() {
        return Err(PassphraseError::EmptySlot(index));
    }
    if word.chars().any(|c| c.is_whitespace()) {
        return Err(PassphraseError::WhitespaceInWord(index));
    }
    Ok(word)
}

/// 将 9 个词按规则拼接成最终口令：小写、单空格连接。
pub fn build(passphrase_words: &[String]) -> Result<String, PassphraseError> {
    if passphrase_words.len() != WORD_COUNT {
        return Err(PassphraseError::WordCount(passphrase_words.len()));
    }
    let mut normalized = Vec::with_capacity(WORD_COUNT);
    for (i, raw) in passphrase_words.iter().enumerate() {
        normalized.push(validate_slot(i, raw)?);
    }
    Ok(normalized.join(" "))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrengthLevel {
    Weak,
    Fair,
    Good,
    Strong,
}

impl StrengthLevel {
    pub fn label(self) -> &'static str {
        match self {
            StrengthLevel::Weak => "弱",
            StrengthLevel::Fair => "一般",
            StrengthLevel::Good => "良好",
            StrengthLevel::Strong => "强",
        }
    }
}

#[derive(Debug, Clone)]
pub struct StrengthReport {
    pub level: StrengthLevel,
    /// 粗略熵估算（bit），仅用于界面提示，不是精确数值。
    pub estimated_bits: f32,
    pub hints: Vec<String>,
}

const COMMON_WEAK: &[&str] = &[
    "password", "pass", "123", "1234", "12345", "123456", "admin", "test", "love", "apple",
    "computer", "secret", "qwerty", "abc", "hello", "world", "i", "a", "the", "to", "me", "you",
    "money", "god", "home",
];

/// 评估 9 词口令强度。只做提示，不阻止提交。
pub fn estimate_strength(words: &[String]) -> StrengthReport {
    let mut bits = 0.0f32;
    let mut hints: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut duplicates = 0usize;
    let mut weak_hits = 0usize;
    let mut filled = 0usize;

    for raw in words {
        let w = normalize_word(raw);
        if w.is_empty() {
            continue;
        }
        filled += 1;
        let mut wbits;
        if w.chars().all(|c| c.is_ascii_digit()) {
            wbits = ((w.len() as f32) * 3.32).clamp(3.0, 13.0);
        } else if COMMON_WEAK.contains(&w.as_str()) {
            wbits = 3.0;
            weak_hits += 1;
        } else {
            let chars = w.chars().count() as f32;
            wbits = (chars * 2.6).clamp(4.0, 13.0);
        }
        if !seen.insert(w) {
            duplicates += 1;
            wbits *= 0.5;
        }
        bits += wbits;
    }

    if filled < WORD_COUNT {
        hints.push(format!("还需填写 {} 个词", WORD_COUNT - filled));
    }
    if duplicates > 0 {
        hints.push(format!("有 {} 个重复的词，建议换成不同的词", duplicates));
    }
    if weak_hits > 0 {
        hints.push("包含很常见的词，容易被猜到".to_string());
    }
    if filled == WORD_COUNT && duplicates == 0 && weak_hits == 0 && bits < 70.0 {
        hints.push("尽量选 9 个互不相关、足够独特的词".to_string());
    }

    let level = if filled < WORD_COUNT || bits < 45.0 {
        StrengthLevel::Weak
    } else if bits < 70.0 {
        StrengthLevel::Fair
    } else if bits < 95.0 {
        StrengthLevel::Good
    } else {
        StrengthLevel::Strong
    };

    StrengthReport {
        level,
        estimated_bits: bits,
        hints,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(words: &[&str]) -> Vec<String> {
        words.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn build_joins_lowercase_single_space() {
        let words = w(&[" Computer", "APPLE ", "river", "Stone", "cloud", "Tiger", "moon", "pencil", "Window "]);
        let joined = build(&words).unwrap();
        assert_eq!(joined, "computer apple river stone cloud tiger moon pencil window");
    }

    #[test]
    fn build_rejects_wrong_count() {
        assert_eq!(build(&w(&["a", "b"])), Err(PassphraseError::WordCount(2)));
    }

    #[test]
    fn validate_rejects_empty_and_inner_space() {
        assert_eq!(validate_slot(0, "   "), Err(PassphraseError::EmptySlot(0)));
        assert_eq!(validate_slot(1, "hello world"), Err(PassphraseError::WhitespaceInWord(1)));
    }

    #[test]
    fn strength_prefers_diverse_words() {
        let weak = w(&["apple", "apple", "apple", "apple", "apple", "apple", "apple", "apple", "apple"]);
        let strong = w(&[
            "quartz", "lantern", "velvet", "compass", "harbor", "meadow", "ember", "canyon", "ripple",
        ]);
        let rw = estimate_strength(&weak);
        let rs = estimate_strength(&strong);
        assert!(rs.estimated_bits > rw.estimated_bits);
        assert!(matches!(rw.level, StrengthLevel::Weak | StrengthLevel::Fair));
        assert!(matches!(rs.level, StrengthLevel::Good | StrengthLevel::Strong));
    }
}
