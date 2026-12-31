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

}
