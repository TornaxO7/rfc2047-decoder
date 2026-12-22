use super::QUESTION_MARK;
use std::string::FromUtf8Error;

pub const PREFIX: &[u8] = "=?".as_bytes();
pub const SUFFIX: &[u8] = "?=".as_bytes();
pub const MAX_LENGTH: usize = 75;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EncodedWord {
    pub charset: Vec<u8>,
    pub encoding: Vec<u8>,
    pub encoded_text: Vec<u8>,
}

impl EncodedWord {
    pub fn new(charset: Vec<u8>, encoding: Vec<u8>, encoded_text: Vec<u8>) -> Self {
        Self {
            charset,
            encoding,
            encoded_text,
        }
    }

    pub fn from_parser(((charset, encoding), encoded_text): ((Vec<u8>, Vec<u8>), Vec<u8>)) -> Self {
        Self::new(charset, encoding, encoded_text)
    }

    /// Returns the amount of `char`s for this encoded word
    pub fn len(&self) -> usize {
        self.get_bytes(true).len()
    }

    pub fn get_bytes(&self, with_delimiters: bool) -> Vec<u8> {
        let mut bytes = Vec::new();

        if with_delimiters {
            bytes.extend(PREFIX);
            bytes.extend(&self.charset);
            bytes.extend(&[QUESTION_MARK]);
            bytes.extend(&self.encoding);
            bytes.extend(&[QUESTION_MARK]);
            bytes.extend(&self.encoded_text);
            bytes.extend(SUFFIX);
        } else {
            bytes.extend(&self.charset);
            bytes.extend(&self.encoding);
            bytes.extend(&self.encoded_text);
        }

        bytes
    }

    pub fn to_utf8_string_lossy(&self) -> String {
        let charset = String::from_utf8_lossy(&self.charset);
        let encoding = String::from_utf8_lossy(&self.encoding);
        let encoded_text = String::from_utf8_lossy(&self.encoded_text);

        format!("=?{}?{}?{}?=", charset, encoding, encoded_text)
    }

    pub fn to_utf8_string(&self) -> Result<String, FromUtf8Error> {
        let charset = String::from_utf8(self.charset.clone())?;
        let encoding = String::from_utf8(self.encoding.clone())?;
        let encoded_text = String::from_utf8(self.encoded_text.clone())?;

        Ok(format!("=?{}?{}?{}?=", charset, encoding, encoded_text))
    }
}
