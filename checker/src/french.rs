//! French typography rules for one translation.
//!
//! A placeholder, a backtick code span and a URL each count as one word. The
//! rules do not apply to their content.

const NO_BREAK_SPACE: char = '\u{a0}';
const NARROW_NO_BREAK_SPACE: char = '\u{202f}';
/// Stands for a placeholder or a code span.
const WORD: char = '\u{e000}';

/// The problems of a text, at most one of each kind.
pub fn issues(text: &str) -> Vec<&'static str> {
    let prose = without_urls(&without_code_spans(&without_placeholders(text)));
    let pairs = || prose.windows(2).map(|pair| (pair[0], pair[1]));
    let rules = [
        (
            pairs().any(|(before, mark)| {
                matches!(before, ' ' | NARROW_NO_BREAK_SPACE) && ":;!?»".contains(mark)
            }),
            "use U+00A0, not a plain or narrow space, before : ; ! ? or »",
        ),
        (lacks_space(&prose), "missing U+00A0 before : ; ! or ?"),
        (
            prose
                .iter()
                .enumerate()
                .any(|(index, mark)| *mark == '«' && prose.get(index + 1) != Some(&NO_BREAK_SPACE)),
            "missing U+00A0 after «",
        ),
        (
            pairs().any(|(before, mark)| mark == '»' && before != NO_BREAK_SPACE),
            "missing U+00A0 before »",
        ),
        (prose.contains(&'\''), "use the typographic apostrophe ’"),
        (prose.contains(&'"'), "use « » for quotation marks"),
        (
            prose.contains(&NARROW_NO_BREAK_SPACE),
            "many embedded fonts have no glyph for U+202F, use U+00A0",
        ),
    ];
    rules
        .into_iter()
        .filter_map(|(broken, message)| broken.then_some(message))
        .collect()
}

/// Whether punctuation sticks to the word before it. A letter, a digit and a
/// few signs can follow the punctuation inside a word, as in `12:30` or
/// `a::b`. A colon between two placeholders can separate a time.
fn lacks_space(prose: &[char]) -> bool {
    (1..prose.len()).any(|index| {
        let (before, mark) = (prose[index - 1], prose[index]);
        let after = prose.get(index + 1).copied();
        ":;!?".contains(mark)
            && !before.is_whitespace()
            && !";!?".contains(before)
            && !(before == WORD && mark == ':' && after == Some(WORD))
            && !after.is_some_and(|after| {
                after.is_alphanumeric()
                    || "_/\\=&:-".contains(after)
                    || after == '.'
                        && prose
                            .get(index + 2)
                            .is_some_and(|next| next.is_alphanumeric())
            })
    })
}

/// Replaces each `{…}`, from the innermost one, by one word.
fn without_placeholders(text: &str) -> Vec<char> {
    let mut output = Vec::new();
    let mut open = Vec::new();
    for character in text.chars() {
        match character {
            '{' => {
                open.push(output.len());
                output.push(character);
            }
            '}' => match open.pop() {
                Some(start) => {
                    output.truncate(start);
                    output.push(WORD);
                }
                None => output.push(character),
            },
            _ => output.push(character),
        }
    }
    output
}

fn without_code_spans(text: &[char]) -> Vec<char> {
    let mut output = Vec::new();
    let mut index = 0;
    while let Some(&character) = text.get(index) {
        let end = (character == '`')
            .then(|| {
                text[index + 1..]
                    .iter()
                    .position(|next| matches!(next, '`' | '\r' | '\n'))
            })
            .flatten()
            .map(|length| index + 1 + length)
            .filter(|end| text[*end] == '`');
        match end {
            Some(end) => {
                output.push(WORD);
                index = end + 1;
            }
            None => {
                output.push(character);
                index += 1;
            }
        }
    }
    output
}

/// Replaces each URL that has a scheme and `//` by a letter.
fn without_urls(text: &[char]) -> Vec<char> {
    let is_scheme = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-');
    let is_path = |c: &&char| !c.is_whitespace() && !"<>\"«»`".contains(**c);
    let mut output: Vec<char> = Vec::new();
    let mut index = 0;
    while let Some(&character) = text.get(index) {
        if text[index..].starts_with(&[':', '/', '/']) {
            let start = output.len() - output.iter().rev().take_while(|c| is_scheme(c)).count();
            let length = text[index + 3..].iter().take_while(is_path).count();
            if length > 0 && output.get(start).is_some_and(char::is_ascii_alphabetic) {
                output.truncate(start);
                output.push('x');
                index += 3 + length;
                continue;
            }
        }
        output.push(character);
        index += 1;
    }
    output
}

#[cfg(test)]
mod tests {
    use super::issues;

    #[test]
    fn accepts_french_text() {
        for text in [
            "Erreur\u{a0}: {name}",
            "Alarme\u{a0}! ",
            "Répéter\u{a0}; aucun",
            "Impossible de résoudre «\u{a0}{name}\u{a0}»",
            "Erreur\u{a0}: {name:?}",
            "Il est 12:30 sur http://exemple.fr",
            "Durée\u{a0}: {count, plural, one {# s} other {# s : x}}",
            "Vérifier l’état",
            "Erreur\u{a0}:{name}",
            "Quoi\u{a0}?!",
            "{h}:{m}",
            "Utilisez `key: value`",
            "Exécuter `echo 'x' \"y\"`",
            "Exécuter `echo quoi? ici`",
        ] {
            assert_eq!(issues(text), [""; 0], "{text:?}");
        }
    }

    #[test]
    fn rejects_broken_text() {
        for text in [
            "Erreur : {name}",
            "Erreur: {name}",
            "Erreur\u{202f}: {name}",
            "Alarme ! ",
            "«{name}»",
            "« {name} »",
            "L'erreur",
            "Dit \"oui\"",
            "Erreur:{name}",
            "Quoi?!",
            "{name}!",
            "(facultatif?)",
            "Vraiment?, dit-il",
            "Quoi?.",
            "Erreur\u{e000}?",
            "L'exemple `echo 'x' `",
            "Exécuter `echo`: ici",
            "Utilisez `key: value",
            "Voir http://exemple.fr ou ceci: non",
        ] {
            assert!(!issues(text).is_empty(), "{text:?}");
        }
    }
}
