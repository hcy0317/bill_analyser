//! Synthetic P-256 authenticator for end-to-end server verifier tests only.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use openssl::{
    bn::BigNumContext,
    ec::{EcGroup, EcKey, PointConversionForm},
    hash::MessageDigest,
    nid::Nid,
    pkey::{PKey, Private},
    sign::Signer,
};
use serde_cbor_2::Value as Cbor;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
pub struct Authenticator {
    key: PKey<Private>,
    pub id: Vec<u8>,
}
impl Authenticator {
    pub fn new() -> Self {
        let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
        Self {
            key: PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap(),
            id: vec![42; 32],
        }
    }
    fn client(challenge: &str, kind: &str, origin: &str) -> Vec<u8> {
        serde_json::to_vec(
            &json!({"type":kind,"challenge":challenge,"origin":origin,"crossOrigin":false}),
        )
        .unwrap()
    }
    fn data(flags: u8, counter: u32) -> Vec<u8> {
        let mut bytes = Sha256::digest(b"bill.example").to_vec();
        bytes.push(flags);
        bytes.extend(counter.to_be_bytes());
        bytes
    }
    pub fn register(&self, challenge: &str, origin: &str, verified: bool) -> Value {
        let ec = self.key.ec_key().unwrap();
        let mut context = BigNumContext::new().unwrap();
        let public = ec
            .public_key()
            .to_bytes(ec.group(), PointConversionForm::UNCOMPRESSED, &mut context)
            .unwrap();
        let cose = Cbor::Map(BTreeMap::from([
            (Cbor::Integer(1), Cbor::Integer(2)),
            (Cbor::Integer(3), Cbor::Integer(-7)),
            (Cbor::Integer(-1), Cbor::Integer(1)),
            (Cbor::Integer(-2), Cbor::Bytes(public[1..33].to_vec())),
            (Cbor::Integer(-3), Cbor::Bytes(public[33..].to_vec())),
        ]));
        let mut auth = Self::data(if verified { 0x45 } else { 0x41 }, 0);
        auth.extend([0_u8; 16]);
        auth.extend((self.id.len() as u16).to_be_bytes());
        auth.extend(&self.id);
        auth.extend(serde_cbor_2::to_vec(&cose).unwrap());
        let attestation = Cbor::Map(BTreeMap::from([
            (Cbor::Text("fmt".into()), Cbor::Text("none".into())),
            (Cbor::Text("attStmt".into()), Cbor::Map(BTreeMap::new())),
            (Cbor::Text("authData".into()), Cbor::Bytes(auth)),
        ]));
        json!({"id":URL_SAFE_NO_PAD.encode(&self.id),"rawId":URL_SAFE_NO_PAD.encode(&self.id),"type":"public-key","extensions":{},"response":{"clientDataJSON":URL_SAFE_NO_PAD.encode(Self::client(challenge,"webauthn.create",origin)),"attestationObject":URL_SAFE_NO_PAD.encode(serde_cbor_2::to_vec(&attestation).unwrap()),"transports":["internal"]}})
    }
    pub fn authenticate(
        &self,
        challenge: &str,
        origin: &str,
        counter: u32,
        verified: bool,
    ) -> Value {
        let client = Self::client(challenge, "webauthn.get", origin);
        let auth = Self::data(if verified { 5 } else { 1 }, counter);
        let mut signed = auth.clone();
        signed.extend(Sha256::digest(&client));
        let mut signer = Signer::new(MessageDigest::sha256(), &self.key).unwrap();
        signer.update(&signed).unwrap();
        let signature = signer.sign_to_vec().unwrap();
        json!({"id":URL_SAFE_NO_PAD.encode(&self.id),"rawId":URL_SAFE_NO_PAD.encode(&self.id),"type":"public-key","extensions":{},"response":{"clientDataJSON":URL_SAFE_NO_PAD.encode(client),"authenticatorData":URL_SAFE_NO_PAD.encode(auth),"signature":URL_SAFE_NO_PAD.encode(signature),"userHandle":null}})
    }
}
