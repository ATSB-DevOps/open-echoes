//! What is kept of the reason that a worker gives for a failure: only what stands in assets/failures.txt.

const LIST: &str = include_str!("../../assets/failures.txt");
/// Longer numbers could be somebody's.
const DIGITS: usize = 6;

fn list() -> impl Iterator<Item = (&'static str, &'static str)> {
    LIST.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(' '))
}
/// Whether a text has this form, in which # stands for a number.
fn fits(form: &str, text: &str) -> bool {
    let mut parts = form.split('#');
    let Some(mut rest) = parts.next().and_then(|p| text.strip_prefix(p)) else { return false };
    for part in parts {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=DIGITS).contains(&digits) {
            return false;
        }
        let Some(after) = rest[digits..].strip_prefix(part) else { return false };
        rest = after;
    }
    rest.is_empty()
}

/// The code and the sentence to keep. A sentence that is not on the list becomes the first one with that code. None when
/// the code is not on the list.
pub fn listed<'a>(code: &'a str, message: &'a str) -> Option<(&'a str, &'a str)> {
    let mut known = list().filter(|(c, _)| fits(c, code)).map(|(_, m)| m).peekable();
    let first = *known.peek()?;
    Some((code, if known.any(|m| fits(m, message)) { message } else { first }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_on_the_list_is_kept() {
        let kept = |code, message| listed(code, message).map(|k| k.1);
        assert_eq!(kept("file_empty", "This page is empty."), Some("This page is empty."));
        assert_eq!(kept("file_empty", "This page is empty. Ali said so."), Some("This file is empty."));
        assert_eq!(kept("file_empty", "The file is too large."), Some("This file is empty."), "a sentence of another code");
        let many = "PDF files with more than 600 pages are not supported.";
        assert_eq!(kept("file_too_large", many), Some(many));
        let identity = "PDF files with more than 850101145678 pages are not supported.";
        assert_eq!(kept("file_too_large", identity), Some("This file is too large or too long to process."));
        assert_eq!(listed("http_502", "x"), Some(("http_502", "The server could not complete this step.")));
        assert!(kept("bila_anda_bayar", "x").is_none() && kept("http_", "x").is_none() && kept("http_1234567", "x").is_none());
    }
    #[test]
    fn the_first_sentence_of_a_code_can_stand_alone() {
        let mut seen = std::collections::HashSet::new();
        for (code, message) in list() {
            assert!(!seen.insert(code) || !message.contains('#'), "{code}: {message}");
        }
        assert!(listed("internal_error", "").is_some());
    }
}
