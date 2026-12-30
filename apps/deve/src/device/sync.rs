//! Only this typed statement can reach the sync signing domain.
use super::{DeviceKey, KeyStore, Signer, SignerKey};
use deve_model::RepoId;
use sha2::{Digest, Sha256};

pub(crate) enum Channel<'a> {
    Direct([u8; 32]),
    #[allow(dead_code)]
    Origin(&'a str),
}
pub(crate) struct Statement<'a> {
    pub repo: RepoId,
    pub dialler: (SignerKey, [u8; 32]),
    pub listener: (SignerKey, [u8; 32]),
    pub channel: Channel<'a>,
}
impl Statement<'_> {
    fn valid_channel(&self) -> bool {
        !matches!(self.channel, Channel::Origin(origin) if !origin.is_ascii())
    }
    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::from(b"deve-notebook.sync-v1\0".as_slice());
        out.extend(self.repo.0);
        out.push(1);
        out.extend(self.dialler.0.0);
        out.extend(self.dialler.1);
        out.push(2);
        out.extend(self.listener.0.0);
        out.extend(self.listener.1);
        match self.channel {
            Channel::Direct(channel) => {
                out.push(0);
                out.extend(channel);
            }
            Channel::Origin(origin) => {
                out.push(1);
                out.extend(origin.as_bytes());
            }
        }
        out
    }
    pub fn binding(&self) -> [u8; 32] {
        Sha256::digest(self.bytes()).into()
    }
    pub fn verify(&self, peer: SignerKey, signature: &[u8; 64]) -> bool {
        self.valid_channel() && deve_ledger::verify_ed25519(&self.bytes(), &peer, signature).is_ok()
    }
}

impl DeviceKey {
    pub(crate) fn prove_sync(&self, statement: &Statement<'_>) -> Option<[u8; 64]> {
        let a = statement.dialler.0;
        let b = statement.listener.0;
        (statement.valid_channel() && a != b && [a, b].contains(&self.public_key()))
            .then(|| self.0.sign(&statement.bytes()).to_bytes())
    }
    #[cfg(test)]
    pub(crate) fn fixture(seed: [u8; 32]) -> Self {
        Self(super::SigningKey::from_bytes(&seed).into())
    }
}

#[test]
fn sync_vectors() {
    let mut s = Statement {
        repo: RepoId([1; 32]),
        dialler: (SignerKey([2; 32]), [3; 32]),
        listener: (SignerKey([4; 32]), [5; 32]),
        channel: Channel::Direct([6; 32]),
    };
    for (channel, len, digest) in [
        (
            Channel::Direct([6; 32]),
            217,
            "f4a2aaf9e3d28f9a702491100e36ddefe204be12fefb024b63cf235c1eb46359",
        ),
        (
            Channel::Origin("https://a.test"),
            199,
            "d9224090d15c479df0a3610ef0cfe47779983301a09b3ea52f09313232488f33",
        ),
    ] {
        s.channel = channel;
        assert_eq!(s.bytes().len(), len);
        assert_eq!(s.binding(), <[u8; 32]>::from(Sha256::digest(s.bytes())));
        assert_eq!(format!("{:x}", Sha256::digest(s.bytes())), digest);
    }
    let key = DeviceKey::fixture([7; 32]);
    s.dialler.0 = key.public_key();
    let sig = key.prove_sync(&s).unwrap();
    assert!(s.verify(key.public_key(), &sig));
    std::mem::swap(&mut s.dialler, &mut s.listener);
    assert!(!s.verify(key.public_key(), &sig));
    s.dialler.0 = key.public_key();
    assert!(key.prove_sync(&s).is_none());
}

#[test]
fn reject_non_ascii_origin() {
    let key = DeviceKey::fixture([7; 32]);
    let origin = Statement {
        repo: RepoId([1; 32]),
        dialler: (key.public_key(), [3; 32]),
        listener: (SignerKey([4; 32]), [5; 32]),
        channel: Channel::Origin("https://é.test"),
    };
    assert!(key.prove_sync(&origin).is_none());
    assert!(!origin.verify(key.public_key(), &key.0.sign(&origin.bytes()).to_bytes()));
}
