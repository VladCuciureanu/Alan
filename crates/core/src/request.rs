//! Signatures on requests to the control service.

use data_encoding::HEXLOWER;
use sha2::{Digest, Sha256};

use crate::{Id, Refused, Result, Secret, keys::hex};

/// The headers of a signed request. The caller supplies a random nonce and uses it once.
pub fn sign(
    device: &Secret,
    method: &str,
    path_with_query: &str,
    time: u64,
    nonce: &[u8; 16],
    body: &[u8],
) -> [(&'static str, String); 4] {
    let nonce = HEXLOWER.encode(nonce);
    let body = HEXLOWER.encode(&Sha256::digest(body));
    let text = format!("alan/v1/request\0{method}\n{path_with_query}\n{time}\n{nonce}\n{body}");
    let signature = HEXLOWER.encode(&device.sign(text.as_bytes()));
    [
        ("Alan-Id", device.id().to_string()),
        ("Alan-Time", time.to_string()),
        ("Alan-Nonce", nonce),
        ("Alan-Sig", signature),
    ]
}

/// Shows the control service that a device it does not know holds an invite: `proof` in `POST /v1/device`.
pub fn registration_proof(invite: &Secret, device: &Id) -> String {
    HEXLOWER.encode(&invite.sign(&registration_text(device)))
}

pub fn check_registration_proof(invite: &Id, device: &Id, proof: &str) -> Result<()> {
    let signature = hex(proof).ok_or(Refused::BadSignature)?;
    invite.verify(&registration_text(device), &signature)
}

fn registration_text(device: &Id) -> Vec<u8> {
    [b"alan/v1/device\0", device.as_bytes().as_slice()].concat()
}
