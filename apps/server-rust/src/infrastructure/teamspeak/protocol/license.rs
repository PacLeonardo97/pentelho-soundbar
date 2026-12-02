use curve25519_dalek::constants::ED25519_BASEPOINT_POINT;
use curve25519_dalek::edwards::{CompressedEdwardsY, EdwardsPoint};
use curve25519_dalek::traits::Identity;
use rand::RngCore;
use sha2::{Digest, Sha512};

use crate::shared::error::{AppError, AppResult};

const LICENSE_ROOT_KEY: [u8; 32] = [
    0xcd, 0x0d, 0xe2, 0xae, 0xd4, 0x63, 0x45, 0x50, 0x9a, 0x7e, 0x3c, 0xfd, 0x8f, 0x68, 0xb3, 0xdc,
    0x75, 0x55, 0xb2, 0x9d, 0xcc, 0xec, 0x73, 0xcd, 0x18, 0x75, 0x0f, 0x99, 0x38, 0x12, 0x40, 0x8a,
];
const MAX_LICENSE_BLOCKS: usize = 8;
const MIN_BLOCK_LEN: usize = 42;

/// Clamps a 32-byte scalar in-place per Ed25519/NaCl convention.
pub fn clamp_scalar(key: &mut [u8; 32]) {
    key[0] &= 0xf8;
    key[31] = (key[31] & 0x7f) | 0x40;
}

/// Generates an ephemeral Ed25519 key pair `(public_key, private_key)` for `clientek`.
pub fn generate_temporary_key() -> ([u8; 32], [u8; 32]) {
    let mut private_key = [0u8; 32];
    rand::rng().fill_bytes(&mut private_key);
    clamp_scalar(&mut private_key);
    let public_point = scalar_mult_raw(&ED25519_BASEPOINT_POINT, &private_key);
    (public_point.compress().to_bytes(), private_key)
}

/// Derives the `TeamSpeak` 3 / 6 shared secret using Ed25519 point arithmetic (matching `NaCl` `ge_scalarmult_vartime`).
pub fn get_shared_secret2(public_key: &[u8; 32], private_key: &[u8; 32]) -> AppResult<[u8; 64]> {
    let mut priv_copy = *private_key;
    priv_copy[31] &= 0x7f;

    let pub_point = CompressedEdwardsY(*public_key)
        .decompress()
        .ok_or_else(|| AppError::bad_request("Ponto Ed25519 da licença inválido"))?;
    let shared_point = scalar_mult_raw(&(-pub_point), &priv_copy);
    let mut shared_bytes = shared_point.compress().to_bytes();
    shared_bytes[31] ^= 0x80;

    let digest = Sha512::digest(shared_bytes);
    let mut out = [0u8; 64];
    out.copy_from_slice(&digest);
    Ok(out)
}

/// Raw 256-bit little-endian scalar multiplication on Ed25519 WITHOUT reducing mod L,
/// preserving the cofactor-8 small-order component identically to `NaCl`'s `ge_scalarmult_vartime`.
fn scalar_mult_raw(point: &EdwardsPoint, scalar_le: &[u8; 32]) -> EdwardsPoint {
    let mut acc = EdwardsPoint::identity();
    let mut addend = *point;
    for &byte in scalar_le {
        for bit in 0..8 {
            if ((byte >> bit) & 1) != 0 {
                acc += addend;
            }
            addend += addend;
        }
    }
    acc
}

/// Parses a `TeamSpeak` 3 / 6 license chain (including TS6 `Ts5Server = 8`) and derives the final 32-byte Ed25519 key.
pub fn derive_license_chain_key(data: &[u8]) -> AppResult<[u8; 32]> {
    if data.is_empty() || data[0] != 1 {
        return Err(AppError::bad_request(
            "Versão de licença TeamSpeak inválida",
        ));
    }

    let mut remaining = &data[1..];
    let mut round = LICENSE_ROOT_KEY;
    let mut block_count = 0usize;

    while !remaining.is_empty() {
        if block_count >= MAX_LICENSE_BLOCKS {
            return Err(AppError::bad_request("Cadeia de licenças muito longa"));
        }
        let (key, hash, consumed) = parse_license_block(remaining)?;
        round = derive_key_from_block(&key, &hash, &round)?;
        remaining = &remaining[consumed..];
        block_count += 1;
    }

    Ok(round)
}

fn parse_license_block(data: &[u8]) -> AppResult<([u8; 32], [u8; 32], usize)> {
    if data.len() < MIN_BLOCK_LEN || data[0] != 0 {
        return Err(AppError::bad_request("Bloco de licença inválido"));
    }
    let block_type = data[33];
    let not_before = u32::from_be_bytes([data[34], data[35], data[36], data[37]]);
    let not_after = u32::from_be_bytes([data[38], data[39], data[40], data[41]]);
    if not_after < not_before {
        return Err(AppError::bad_request(
            "Datas de validade da licença inválidas",
        ));
    }

    let payload_read = match block_type {
        0 => 5 + read_null_len(data.get(46..).unwrap_or(&[]))?,
        2 => 6 + read_null_len(data.get(47..).unwrap_or(&[]))?,
        8 => {
            let prop_count = usize::from(*data.get(43).unwrap_or(&0));
            let mut pos = 44;
            for _ in 0..prop_count {
                let len = usize::from(
                    *data
                        .get(pos)
                        .ok_or_else(|| AppError::bad_request("Propriedade TS6 truncada"))?,
                );
                pos += 1 + len;
                if pos > data.len() {
                    return Err(AppError::bad_request("Propriedade TS6 fora do limite"));
                }
            }
            pos - MIN_BLOCK_LEN
        }
        32 => 0,
        other => {
            return Err(AppError::bad_request(format!(
                "Tipo de bloco de licença desconhecido: {other}"
            )));
        }
    };

    let all_len = MIN_BLOCK_LEN + payload_read;
    if all_len > data.len() {
        return Err(AppError::bad_request("Bloco de licença truncado"));
    }

    let mut key = [0u8; 32];
    key.copy_from_slice(&data[1..33]);

    let full_hash = Sha512::digest(&data[1..all_len]);
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&full_hash[..32]);

    Ok((key, hash, all_len))
}

fn read_null_len(slice: &[u8]) -> AppResult<usize> {
    slice
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| AppError::bad_request("String de licença sem terminador nulo"))
}

fn derive_key_from_block(
    block_key: &[u8; 32],
    block_hash: &[u8; 32],
    parent: &[u8; 32],
) -> AppResult<[u8; 32]> {
    let mut scalar = *block_hash;
    clamp_scalar(&mut scalar);

    let pub_point = CompressedEdwardsY(*block_key)
        .decompress()
        .ok_or_else(|| AppError::bad_request("Chave Ed25519 do bloco inválida"))?;
    let par_point = CompressedEdwardsY(*parent)
        .decompress()
        .ok_or_else(|| AppError::bad_request("Chave pai Ed25519 inválida"))?;

    let result = scalar_mult_raw(&(-pub_point), &scalar) + (-par_point);
    let mut out = result.compress().to_bytes();
    out[31] ^= 0x80;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_honeybbq_get_shared_secret2_reference_vector() {
        let mut priv_key = [0x42u8; 32];
        clamp_scalar(&mut priv_key);
        let shared = get_shared_secret2(&LICENSE_ROOT_KEY, &priv_key).expect("shared");
        assert_eq!(
            hex::encode(shared),
            "54e76e88c305f73d6692a382cd055b84b0cc78ba56e8b25f9f9a1e79e5398f6ec150b8e5bede611f0bee89845478eaf636638050cf168f5aaf420ff4a24f41d0"
        );
    }

    #[test]
    fn matches_honeybbq_ts6_license_chain_derivation() {
        use base64::Engine;
        let lic = base64::engine::general_purpose::STANDARD
            .decode("AQCszvSn0lrPd+6ApykimNA8CnG9TbioE8YYfGrGAk+CygAYc5IAGstsgAAAAQRUZWFtU3BlYWsgU3lzdGVtcyBHbWJIAACw+iCQPTPnNcsAiMPKCsnlzJxv6VB6aJlK2Ag0+44CFQgaBFoAGn2kAAcDBgEBAAAAIBkCAFRlYW1TcGVhayBTeXN0ZW1zIEdtYkgABgMBAAAABgAdCa75hcFmzZL5V2lLVJaoqh5/lfoC2DWaoZtMXT43qCAaLVDGGi35hg==")
            .expect("b64");
        let derived = derive_license_chain_key(&lic).expect("derive");
        assert_eq!(
            hex::encode(derived),
            "d736b7382cb6d680d6e79782a0c9447016f9429963006a736707b73b2628bc53"
        );
    }
}
