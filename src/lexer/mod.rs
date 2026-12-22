pub mod encoded_word;

use crate::decoder::RecoverStrategy;
use chumsky::{extra, prelude::*, text::whitespace, Parser};
use encoded_word::EncodedWord;
use std::{collections::HashSet, fmt::Display, string::FromUtf8Error};
use thiserror::Error;

pub const QUESTION_MARK: u8 = b'?';
const SPACE: u8 = b' ';

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValidationErrors {
    pub too_long_encoded_words: Vec<String>,
    pub invalid_utf8: Vec<(String, FromUtf8Error)>,
}

impl ValidationErrors {
    pub fn is_empty(&self) -> bool {
        self.too_long_encoded_words.is_empty() && self.invalid_utf8.is_empty()
    }
}

impl Display for ValidationErrors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let too_long_encoded_words: String = self
            .too_long_encoded_words
            .iter()
            .map(|encoded_word| format!("\t\t'{}'\n", encoded_word))
            .collect();

        let invalid_utf8: String = self
            .invalid_utf8
            .iter()
            .map(|(lossy, err)| format!("\t\t'{lossy}': {err:?}\n"))
            .collect();

        write!(
            f,
            r#"
Couldn't decode encoded words:
    - Too long encoded words:
        {too_long_encoded_words}
    - Invalid UTF-8 encoded words:
        {invalid_utf8}
"#
        )
    }
}

/// All errors which the lexer can throw.
#[derive(Error, Debug, Clone, PartialEq)]
pub enum Error {
    #[error("cannot parse bytes into tokens: {0}")]
    ParseBytesError(String),
    #[error("{0}")]
    ValidationErrors(ValidationErrors),
}

pub type Tokens = Vec<Token>;

#[derive(Debug, Clone, PartialEq, Hash, Eq)]
pub enum Token {
    ClearText(Vec<u8>),
    EncodedWord(EncodedWord),
}

impl Token {
    /// Returns the amount of bytes which the token holds
    pub fn len(&self) -> usize {
        match self {
            Self::ClearText(clear_text) => clear_text.len(),
            Self::EncodedWord(encoded_word) => encoded_word.len(),
        }
    }
}

pub fn run(
    encoded_bytes: &[u8],
    too_long_encoded_word_recovery: RecoverStrategy,
    invalid_utf8_recovery: RecoverStrategy,
) -> Result<Tokens, Error> {
    let skip_too_long_encoded_word = too_long_encoded_word_recovery == RecoverStrategy::Skip;
    let skip_invalid_utf8 = invalid_utf8_recovery == RecoverStrategy::Skip;

    let tokens = get_parser(skip_too_long_encoded_word, skip_invalid_utf8)
        .parse(encoded_bytes)
        .into_result()
        .map_err(|err| {
            let mut msg = String::new();

            if !err.is_empty() {
                for e in err {
                    msg.push_str(&format!("{}\n", e));
                }
            }

            Error::ParseBytesError(msg)
        })?;

    let should_too_long_encoded_word_abort =
        too_long_encoded_word_recovery == RecoverStrategy::Abort;
    let should_invalid_utf8_recovery_abort = invalid_utf8_recovery == RecoverStrategy::Abort;

    validate_tokens(
        tokens,
        should_too_long_encoded_word_abort,
        should_invalid_utf8_recovery_abort,
    )
}

fn get_parser<'src>(
    skip_too_long_encoded_word: bool,
    skip_invalid_utf8: bool,
) -> impl Parser<'src, &'src [u8], Tokens, extra::Err<Simple<'src, u8>>> {
    let encoded_words_in_a_row = {
        let following_encoded_word = whitespace().ignore_then(
            encoded_word_parser(skip_too_long_encoded_word, skip_invalid_utf8).rewind(),
        );
        encoded_word_parser(skip_too_long_encoded_word, skip_invalid_utf8)
            .then_ignore(following_encoded_word)
    };

    let single_encoded_word = encoded_word_parser(skip_too_long_encoded_word, skip_invalid_utf8);
    let single_clear_text = clear_text_parser(skip_too_long_encoded_word, skip_invalid_utf8);

    encoded_words_in_a_row
        .or(single_encoded_word)
        .or(single_clear_text)
        .repeated()
        .collect()
}

fn clear_text_parser<'src>(
    skip_encoded_word_length: bool,
    skip_invalid_utf8: bool,
) -> impl Parser<'src, &'src [u8], Token, extra::Err<Simple<'src, u8>>> {
    any()
        .and_is(
            encoded_word_parser(skip_encoded_word_length, skip_invalid_utf8)
                .rewind()
                .ignored()
                .or(end())
                .not(),
        )
        .repeated()
        .collect::<Vec<u8>>()
        .try_map(|chars, span| {
            if chars.is_empty() {
                Err(Simple::new(None, span))
            } else {
                Ok(Token::ClearText(chars))
            }
        })
}

fn encoded_word_parser<'src>(
    skip_encoded_word_length: bool,
    skip_invalid_utf8: bool,
) -> impl Parser<'src, &'src [u8], Token, extra::Err<Simple<'src, u8>>> {
    let convert_to_token = move |encoded_word: EncodedWord| {
        let should_skip_too_long_encoded_word =
            encoded_word.len() > encoded_word::MAX_LENGTH && skip_encoded_word_length;
        let should_skip_invalid_utf8 = encoded_word.to_utf8_string().is_err() && skip_invalid_utf8;

        if should_skip_too_long_encoded_word || should_skip_invalid_utf8 {
            Token::ClearText(encoded_word.get_bytes(true))
        } else {
            Token::EncodedWord(encoded_word)
        }
    };

    let is_especial = |c: u8| get_especials().contains(&c);

    let token = any().filter(move |&c: &u8| c != SPACE && !c.is_ascii_control() && !is_especial(c));
    let charset = token.repeated().at_least(1).collect::<Vec<u8>>();
    let encoding = token.repeated().at_least(1).collect::<Vec<u8>>();
    let encoded_text = any()
        .filter(|&c: &u8| c != QUESTION_MARK && c != SPACE)
        .repeated()
        .collect::<Vec<u8>>();

    just(encoded_word::PREFIX)
        .ignore_then(charset)
        .then_ignore(just(QUESTION_MARK))
        .then(encoding)
        .then_ignore(just(QUESTION_MARK))
        .then(encoded_text)
        .then_ignore(just(encoded_word::SUFFIX))
        .map(EncodedWord::from_parser)
        .map(convert_to_token)
}

fn get_especials() -> HashSet<u8> {
    "()<>@,;:/[]?.=".bytes().collect()
}

fn validate_tokens(
    mut tokens: Tokens,
    should_too_long_encoded_word_abort: bool,
    should_invalid_utf8_recovery_abort: bool,
) -> Result<Tokens, Error> {
    let mut validation_errors = ValidationErrors::default();

    for token in tokens.iter_mut() {
        if let Token::EncodedWord(encoded_word) = token {
            let utf8_checked_encoded_word = match encoded_word.to_utf8_string() {
                Ok(utf8_checked) => utf8_checked,
                Err(err) => {
                    let lossy = encoded_word.to_utf8_string_lossy();

                    if should_invalid_utf8_recovery_abort {
                        validation_errors.invalid_utf8.push((lossy, err));
                        continue;
                    } else {
                        encoded_word.charset = String::from_utf8_lossy(&encoded_word.charset)
                            .as_bytes()
                            .to_vec();
                        encoded_word.encoded_text =
                            String::from_utf8_lossy(&encoded_word.encoded_text)
                                .as_bytes()
                                .to_vec();
                        encoded_word.encoding = String::from_utf8_lossy(&encoded_word.encoding)
                            .as_bytes()
                            .to_vec();

                        debug_assert_eq!(lossy, encoded_word.to_utf8_string().unwrap());
                        lossy
                    }
                }
            };

            if should_too_long_encoded_word_abort && token.len() > encoded_word::MAX_LENGTH {
                validation_errors
                    .too_long_encoded_words
                    .push(utf8_checked_encoded_word);
                continue;
            }
        }
    }

    if validation_errors.is_empty() {
        Ok(tokens)
    } else {
        Err(Error::ValidationErrors(validation_errors))
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        lexer::{encoded_word::EncodedWord, get_parser, run, Error, Token, ValidationErrors},
        RecoverStrategy,
    };
    use chumsky::Parser;

    #[test]
    fn encoded_word() {
        let parser = get_parser(false, false);
        let message = "=?ISO-8859-1?Q?Yeet?=".as_bytes();

        let parsed = parser.parse(message).unwrap();

        assert_eq!(
            parsed,
            vec![Token::EncodedWord(EncodedWord {
                charset: "ISO-8859-1".as_bytes().to_vec(),
                encoding: "Q".as_bytes().to_vec(),
                encoded_text: "Yeet".as_bytes().to_vec(),
            })]
        );
    }

    #[test]
    fn clear_text() {
        let parser = get_parser(false, false);
        let message = "I use Arch by the way".as_bytes();

        let parsed = parser.parse(message).unwrap();

        assert_eq!(
            parsed,
            vec![Token::ClearText(
                "I use Arch by the way".as_bytes().to_vec()
            )]
        );
    }

    // The following examples are from the encoded-form table in section 8:
    // https://datatracker.ietf.org/doc/html/rfc2047#section-8
    #[test]
    fn encoded_from_1() {
        let parser = get_parser(false, false);
        let message = "=?ISO-8859-1?Q?a?=".as_bytes();

        let parsed = parser.parse(message).unwrap();

        assert_eq!(
            parsed,
            vec![Token::EncodedWord(EncodedWord {
                charset: "ISO-8859-1".as_bytes().to_vec(),
                encoding: "Q".as_bytes().to_vec(),
                encoded_text: "a".as_bytes().to_vec()
            })]
        );
    }

    // see encoded_from_1
    #[test]
    fn encoded_from_2() {
        let parser = get_parser(false, false);
        let message = "=?ISO-8859-1?Q?a?= b".as_bytes();

        let parsed = parser.parse(message).unwrap();

        assert_eq!(
            parsed,
            vec![
                Token::EncodedWord(EncodedWord {
                    charset: "ISO-8859-1".as_bytes().to_vec(),
                    encoding: "Q".as_bytes().to_vec(),
                    encoded_text: "a".as_bytes().to_vec(),
                }),
                Token::ClearText(" b".as_bytes().to_vec()),
            ]
        );
    }

    // see encoded_from_1
    #[test]
    fn encoded_from_3() {
        let parser = get_parser(false, false);
        let message = "=?ISO-8859-1?Q?a?= =?ISO-8859-1?Q?b?=".as_bytes();

        let parsed = parser.parse(message).unwrap();

        assert_eq!(
            parsed,
            vec![
                Token::EncodedWord(EncodedWord {
                    charset: "ISO-8859-1".as_bytes().to_vec(),
                    encoding: "Q".as_bytes().to_vec(),
                    encoded_text: "a".as_bytes().to_vec(),
                }),
                Token::EncodedWord(EncodedWord {
                    charset: "ISO-8859-1".as_bytes().to_vec(),
                    encoding: "Q".as_bytes().to_vec(),
                    encoded_text: "b".as_bytes().to_vec()
                })
            ]
        );
    }

    /// Test if parser can parse multiple encoded words in a row
    /// See: https://datatracker.ietf.org/doc/html/rfc2047#section-8
    #[test]
    fn multiple_encoded_words() {
        let parser = get_parser(false, false);
        let message = "=?ISO-8859-1?Q?a?= =?ISO-8859-1?Q?b?= =?ISO-8859-1?Q?c?=".as_bytes();

        let parsed = parser.parse(message).unwrap();

        assert_eq!(
            parsed,
            vec![
                Token::EncodedWord(EncodedWord {
                    charset: "ISO-8859-1".as_bytes().to_vec(),
                    encoding: "Q".as_bytes().to_vec(),
                    encoded_text: "a".as_bytes().to_vec(),
                }),
                Token::EncodedWord(EncodedWord {
                    charset: "ISO-8859-1".as_bytes().to_vec(),
                    encoding: "Q".as_bytes().to_vec(),
                    encoded_text: "b".as_bytes().to_vec()
                }),
                Token::EncodedWord(EncodedWord {
                    charset: "ISO-8859-1".as_bytes().to_vec(),
                    encoding: "Q".as_bytes().to_vec(),
                    encoded_text: "c".as_bytes().to_vec()
                })
            ]
        );
    }

    #[test]
    fn ignore_mutiple_spaces_between_encoded_words() {
        let parser = get_parser(false, false);
        let message =
            "=?ISO-8859-1?Q?a?=                               =?ISO-8859-1?Q?b?=".as_bytes();

        let parsed = parser.parse(message).unwrap();

        assert_eq!(
            parsed,
            vec![
                Token::EncodedWord(EncodedWord {
                    charset: "ISO-8859-1".as_bytes().to_vec(),
                    encoding: "Q".as_bytes().to_vec(),
                    encoded_text: "a".as_bytes().to_vec(),
                }),
                Token::EncodedWord(EncodedWord {
                    charset: "ISO-8859-1".as_bytes().to_vec(),
                    encoding: "Q".as_bytes().to_vec(),
                    encoded_text: "b".as_bytes().to_vec()
                })
            ]
        );
    }

    /// An encoded word with more then 75 chars should panic
    #[test]
    fn err_on_too_long_encoded_word() {
        // "=?" (2) + "ISO-8859-1" (10) + "?" (1) + "Q" (1) + "?" (1) + 'a' (60) + "?=" (2)
        // = 2 + 10 + 1 + 1 + 1 + 60 + 2
        // = 77 => too long
        let message =
            "=?ISO-8859-1?Q?aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa?="
                .as_bytes();
        let parsed = run(message, RecoverStrategy::Abort, RecoverStrategy::Abort);

        assert_eq!(
            parsed,
            Err(Error::ValidationErrors(ValidationErrors {
                too_long_encoded_words: vec![EncodedWord {
                    charset: "ISO-8859-1".as_bytes().to_vec(),
                    encoding: "Q".as_bytes().to_vec(),
                    encoded_text: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                        .as_bytes()
                        .to_vec(),
                }
                .to_utf8_string()
                .unwrap()],
                invalid_utf8: vec![]
            }))
        );
    }

    #[test]
    fn non_utf8_bytes() {
        let mut input = b"=?utf-8?Q?".to_vec();
        input.push(0xff);
        input.extend([b'a'; 63]);
        input.extend(b"?=");

        let result = run(&input, RecoverStrategy::Abort, RecoverStrategy::Abort);

        let err = result.unwrap_err();
        let Error::ValidationErrors(errors) = err else {
            panic!();
        };

        assert!(errors.too_long_encoded_words.is_empty());
        assert_eq!(errors.invalid_utf8.len(), 1);
        assert_eq!(
            errors.invalid_utf8[0].0,
            "=?utf-8?Q?�aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa?="
        );
    }

    #[test]
    fn encoded_word_has_especials() {
        let parser = get_parser(false, false);
        let message = "=?ISO-8859-1(?Q?a?=".as_bytes();
        let parsed = parser.parse(message).unwrap();

        assert_eq!(parsed, vec![Token::ClearText(message.to_vec())]);
    }
}
