//! A single copyable value for a v3 pairing invitation, certificate pin and port.

use super::{identity, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

const PREFIX: &str = "YL1-";
const SECRET_BYTES: usize = 32;
const BINARY_BYTES: usize = 2 + 2 * SECRET_BYTES;
const ENCODED_LEN: usize = 88;
const INVALID: &str = "Enter a valid connection key.";

pub(super) struct ConnectionKey {
    pub(super) port: u16,
    pub(super) pin: String,
    pub(super) invite: String,
}

fn hex_bytes(text: &str) -> Result<[u8; SECRET_BYTES]> {
    if text.len() != SECRET_BYTES * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(INVALID.into());
    }
    let mut bytes = [0; SECRET_BYTES];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
            .map_err(|_| INVALID)?;
    }
    Ok(bytes)
}

pub(super) fn encode(port: u16, pin: &str, invite: &str) -> Result<String> {
    if port == 0 {
        return Err(INVALID.into());
    }
    let mut bytes = [0; BINARY_BYTES];
    bytes[..2].copy_from_slice(&port.to_be_bytes());
    bytes[2..2 + SECRET_BYTES].copy_from_slice(&hex_bytes(&identity::normalize_pin(pin)?)?);
    bytes[2 + SECRET_BYTES..].copy_from_slice(&hex_bytes(invite)?);
    Ok(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
}

pub(super) fn decode(input: &str) -> Result<ConnectionKey> {
    let encoded = input.trim().strip_prefix(PREFIX)
        .filter(|text| text.len() == ENCODED_LEN).ok_or(INVALID)?;
    let bytes: [u8; BINARY_BYTES] = URL_SAFE_NO_PAD.decode(encoded)
        .map_err(|_| INVALID)?.try_into().map_err(|_| INVALID)?;
    let port = u16::from_be_bytes([bytes[0], bytes[1]]);
    if port == 0 {
        return Err(INVALID.into());
    }
    Ok(ConnectionKey {
        port,
        pin: identity::hex(&bytes[2..2 + SECRET_BYTES]),
        invite: identity::hex(&bytes[2 + SECRET_BYTES..]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_one_key_with_normalized_pin_and_port() {
        let pin = "A9:".repeat(32);
        let invite = "eb".repeat(32);
        let text = encode(17685, &pin, &invite).unwrap();
        assert_eq!(text.len(), PREFIX.len() + ENCODED_LEN);
        let key = decode(&format!("  {text}\n")).unwrap();
        assert_eq!(key.port, 17685);
        assert_eq!(key.pin, "a9".repeat(32));
        assert_eq!(key.invite, invite);
    }

    #[test]
    fn rejects_malformed_versions_payloads_and_zero_port_without_echoing_input() {
        let text = encode(1, &"ab".repeat(32), &"cd".repeat(32)).unwrap();
        for malformed in [
            text.replacen('1', "2", 1),
            format!("{text}="),
            format!("{}+", &text[..text.len() - 1]),
            format!("{}\n{}", &text[..12], &text[12..]),
            format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode([0; BINARY_BYTES])),
        ] {
            assert_eq!(decode(&malformed).err().as_deref(), Some(INVALID));
        }
        assert!(encode(0, &"ab".repeat(32), &"cd".repeat(32)).is_err());
    }
}
