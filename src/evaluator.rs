use base64::{
    alphabet,
    engine::{GeneralPurpose, GeneralPurposeConfig},
    Engine,
};
use charset::Charset;
use std::{result, string};
use thiserror::Error;

use crate::parser::{ClearText, Encoding, ParsedEncodedWord, ParsedEncodedWords};

/// All errors which the evaluator can throw.
#[derive(Error, Debug, PartialEq)]
pub enum Error {
    #[error(transparent)]
    DecodeUtf8Error(#[from] string::FromUtf8Error),
    #[error(transparent)]
    DecodeBase64Error(#[from] base64::DecodeError),
    #[error(transparent)]
    DecodeQuotedPrintableError(#[from] quoted_printable::QuotedPrintableError),
}

type Result<T> = result::Result<T, Error>;

fn decode_base64(encoded_bytes: Vec<u8>) -> Result<Vec<u8>> {
    let base64_decoder = {
        let config = GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true);
        GeneralPurpose::new(&alphabet::STANDARD, config)
    };

    let decoded_bytes = base64_decoder.decode(encoded_bytes)?;

    Ok(decoded_bytes)
}

fn decode_quoted_printable(encoded_bytes: Vec<u8>) -> Result<Vec<u8>> {
    let parse_mode = quoted_printable::ParseMode::Robust;

    const SPACE: u8 = b' ';
    const UNDERSCORE: u8 = b'_';

    let encoded_bytes = encoded_bytes
        .iter()
        .map(|b| if *b == UNDERSCORE { SPACE } else { *b })
        .collect::<Vec<_>>();

    let decoded_bytes = quoted_printable::decode(encoded_bytes, parse_mode)?;

    Ok(decoded_bytes)
}

fn decode_with_encoding(encoding: Encoding, encoded_bytes: Vec<u8>) -> Result<Vec<u8>> {
    match encoding {
        Encoding::B => decode_base64(encoded_bytes),
        Encoding::Q => decode_quoted_printable(encoded_bytes),
    }
}

fn decode_with_charset(charset: Option<Charset>, decoded_bytes: Vec<u8>) -> Result<String> {
    let decoded_str = match charset {
        Some(charset) => charset.decode(&decoded_bytes).0,
        None => charset::decode_ascii(&decoded_bytes),
    };

    Ok(decoded_str.into_owned())
}

fn decode_utf8_string(clear_text: ClearText) -> Result<String> {
    let decoded_bytes = String::from_utf8(clear_text)?;
    Ok(decoded_bytes)
}

fn can_join(charset: Option<Charset>) -> bool {
    charset.is_none_or(Charset::is_ascii_compatible)
}

pub fn run(parsed_encoded_words: ParsedEncodedWords) -> Result<String> {
    let mut decoded = String::new();
    // Adjacent encoded words with the same charset are decoded together, so a
    // multi-byte character split across two of them is kept in one piece.
    // Charsets that are not ASCII compatible (ISO-2022-JP, UTF-7, UTF-16) are
    // still decoded word by word: ISO-2022-JP words each carry their own escape
    // sequences, and joining them would turn those into decoding errors.
    let mut pending: Option<(Option<Charset>, Vec<u8>)> = None;

    for parsed_encoded_word in parsed_encoded_words {
        match parsed_encoded_word {
            ParsedEncodedWord::ClearText(clear_text) => {
                if let Some((charset, bytes)) = pending.take() {
                    decoded.push_str(&decode_with_charset(charset, bytes)?);
                }
                decoded.push_str(&decode_utf8_string(clear_text)?);
            }
            ParsedEncodedWord::EncodedWord {
                charset,
                encoding,
                encoded_text,
            } => {
                let bytes = decode_with_encoding(encoding, encoded_text)?;
                match &mut pending {
                    Some((pending_charset, pending_bytes))
                        if *pending_charset == charset && can_join(charset) =>
                    {
                        pending_bytes.extend(bytes);
                    }
                    _ => {
                        if let Some((charset, bytes)) = pending.take() {
                            decoded.push_str(&decode_with_charset(charset, bytes)?);
                        }
                        pending = Some((charset, bytes));
                    }
                }
            }
        }
    }

    if let Some((charset, bytes)) = pending {
        decoded.push_str(&decode_with_charset(charset, bytes)?);
    }

    Ok(decoded)
}
