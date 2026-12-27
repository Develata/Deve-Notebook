//! The public descriptor for repository creation.
#[cfg(all(unix, test))]
mod command;
/// A repository descriptor as argv text: the root's **public** key then the
/// nonce, 48 bytes as 96 lowercase hexadecimal digits (B2). Both are public
/// (`RepoId` is their hash), so argv may carry them; no secret ever does.
pub fn descriptor_to_hex(descriptor: &deve_ledger::Descriptor) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(96);
    for byte in descriptor.root_key.0.iter().chain(&descriptor.nonce) {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

/// Parses [`descriptor_to_hex`]'s text. Only the shape is judged here: whether
/// the key is valid and the pair hashes to the pin is the store's to decide.
pub fn descriptor_from_hex(text: &str) -> Result<deve_ledger::Descriptor, &'static str> {
    if text.len() != 96 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected 96 hexadecimal digits");
    }
    let mut bytes = [0u8; 48];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap();
    }
    let (root, nonce) = bytes.split_at(32);
    Ok(deve_ledger::Descriptor {
        root_key: deve_model::SignerKey(root.try_into().unwrap()),
        nonce: nonce.try_into().unwrap(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_text_round_trips_and_rejects_bad_shapes() {
        let descriptor = deve_ledger::Descriptor {
            root_key: deve_model::SignerKey([0xab; 32]),
            nonce: [0x01; 16],
        };
        let text = descriptor_to_hex(&descriptor);
        assert_eq!(text.len(), 96);
        assert_eq!(&text[..4], "abab");
        assert_eq!(&text[64..], "01".repeat(16));
        assert_eq!(descriptor_from_hex(&text), Ok(descriptor));
        assert!(descriptor_from_hex(&text[..95]).is_err());
        assert!(descriptor_from_hex(&format!("{text}0")).is_err());
        assert!(descriptor_from_hex(&text.replacen("ab", "zz", 1)).is_err());
        assert!(descriptor_from_hex("").is_err());
        // A multibyte character must not be sliced mid-way.
        assert!(descriptor_from_hex(&"é".repeat(48)).is_err());
    }
}
