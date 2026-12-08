use base64::Engine;
use p256::ecdh::diffie_hellman;
use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{DerSignature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use rand::RngCore;
use sha1::{Digest as Sha1Digest, Sha1};

use crate::shared::error::{AppError, AppResult};

/// A `TeamSpeak` 3 / 6 client identity: P-256 private scalar + proof-of-work offset.
/// Serializes to `<base64(d)>:<offset>`, byte-for-byte compatible with `@honeybbq/teamspeak`.
#[derive(Clone)]
pub struct TsIdentity {
    secret: SecretKey,
    pub offset: u64,
}

impl TsIdentity {
    pub fn generate(target_level: u32) -> Self {
        let mut raw = [0u8; 32];
        let secret = loop {
            rand::rng().fill_bytes(&mut raw);
            if let Ok(sk) = SecretKey::from_slice(&raw) {
                break sk;
            }
        };
        let mut identity = Self { secret, offset: 0 };
        identity.upgrade_to_level(target_level);
        identity
    }

    pub fn parse(raw: &str) -> AppResult<Self> {
        let (d_b64, offset_str) = raw
            .rsplit_once(':')
            .ok_or_else(|| AppError::bad_request("Identidade TeamSpeak inválida"))?;
        let offset: u64 = offset_str
            .parse()
            .map_err(|_| AppError::bad_request("Offset de identidade inválido"))?;
        let d_bytes = base64::engine::general_purpose::STANDARD
            .decode(d_b64)
            .map_err(|_| AppError::bad_request("Chave privada base64 inválida"))?;
        if d_bytes.is_empty() || d_bytes.len() > 32 {
            return Err(AppError::bad_request("Tamanho de chave privada inválido"));
        }
        let mut padded = [0u8; 32];
        padded[32 - d_bytes.len()..].copy_from_slice(&d_bytes);
        let secret = SecretKey::from_slice(&padded)
            .map_err(|_| AppError::bad_request("Escalar P-256 inválido"))?;
        Ok(Self { secret, offset })
    }

    pub fn export(&self) -> String {
        let bytes = self.secret.to_bytes();
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!("{b64}:{}", self.offset)
    }

    /// Canonical `TeamSpeak` ASN.1 DER P-256 public key encoded as Base64.
    pub fn public_key_base64(&self) -> String {
        let pub_key = self.secret.public_key();
        let point = pub_key.to_sec1_point(false);
        let x = point.x().expect("uncompressed x");
        let y = point.y().expect("uncompressed y");
        encode_ts_public_key(x, y)
    }

    pub fn security_level(&self) -> u32 {
        level_at(&self.public_key_base64(), self.offset)
    }

    pub fn upgrade_to_level(&mut self, target_level: u32) {
        let pub_b64 = self.public_key_base64();
        while level_at(&pub_b64, self.offset) < target_level {
            self.offset = self.offset.wrapping_add(1);
        }
    }

    /// Signs `data` with ECDSA-P256-SHA256 returning ASN.1 DER signature bytes.
    pub fn sign_sha256(&self, data: &[u8]) -> Vec<u8> {
        let signing_key = SigningKey::from(&self.secret);
        let sig: DerSignature = signing_key.sign(data);
        sig.as_bytes().to_vec()
    }

    /// Legacy P-256 ECDH shared secret hashed with SHA-1.
    pub fn ecdh_sha1(&self, server_pub_der: &[u8]) -> AppResult<[u8; 20]> {
        let server_pub = import_ts_public_key(server_pub_der)?;
        let shared = diffie_hellman(self.secret.to_nonzero_scalar(), server_pub.as_affine());
        let digest = Sha1::digest(shared.raw_secret_bytes());
        let mut out = [0u8; 20];
        out.copy_from_slice(&digest);
        Ok(out)
    }
}

pub fn verify_server_signature(server_pub_der: &[u8], data: &[u8], sig_der: &[u8]) -> bool {
    let Ok(pub_key) = import_ts_public_key(server_pub_der) else {
        return false;
    };
    let verifying_key = VerifyingKey::from(&pub_key);
    let Ok(sig) = DerSignature::from_bytes(sig_der) else {
        return false;
    };
    verifying_key.verify(data, &sig).is_ok()
}

pub fn import_ts_public_key(der: &[u8]) -> AppResult<PublicKey> {
    let (x, y) = parse_ts_canonical_public_key(der).or_else(|_| parse_ts_legacy_public_key(der))?;
    let mut uncompressed = [0u8; 65];
    uncompressed[0] = 0x04;
    uncompressed[1..33].copy_from_slice(&x);
    uncompressed[33..65].copy_from_slice(&y);
    PublicKey::from_sec1_bytes(&uncompressed)
        .map_err(|_| AppError::bad_request("Invalid P-256 public key"))
}

fn level_at(public_key_b64: &str, offset: u64) -> u32 {
    let mut hasher = Sha1::new();
    hasher.update(public_key_b64.as_bytes());
    hasher.update(offset.to_string().as_bytes());
    let digest = hasher.finalize();
    count_leading_zeros(&digest)
}

fn count_leading_zeros(bytes: &[u8]) -> u32 {
    // TS3/TS6 counts trailing zero bits from the least-significant bit of byte[0]
    // (Wait: let's match standard TS3: bits from bit 0 of byte 0 upward!)
    let mut zeros = 0u32;
    for &b in bytes {
        if b == 0 {
            zeros += 8;
        } else {
            zeros += b.trailing_zeros();
            break;
        }
    }
    zeros
}

fn encode_ts_public_key(x: &[u8], y: &[u8]) -> String {
    let bit_string = encode_der_tlv(0x03, &[0x07, 0x00]);
    let int_size = encode_der_tlv(0x02, &[32]);
    let int_x = encode_der_tlv(0x02, &encode_positive_int(x));
    let int_y = encode_der_tlv(0x02, &encode_positive_int(y));

    let mut seq_body =
        Vec::with_capacity(bit_string.len() + int_size.len() + int_x.len() + int_y.len());
    seq_body.extend_from_slice(&bit_string);
    seq_body.extend_from_slice(&int_size);
    seq_body.extend_from_slice(&int_x);
    seq_body.extend_from_slice(&int_y);
    let der = encode_der_tlv(0x30, &seq_body);
    base64::engine::general_purpose::STANDARD.encode(der)
}

fn encode_positive_int(bytes: &[u8]) -> Vec<u8> {
    let trimmed = bytes
        .iter()
        .position(|&b| b != 0)
        .map_or(&bytes[bytes.len() - 1..], |idx| &bytes[idx..]);
    if (trimmed[0] & 0x80) != 0 {
        let mut out = Vec::with_capacity(trimmed.len() + 1);
        out.push(0x00);
        out.extend_from_slice(trimmed);
        out
    } else {
        trimmed.to_vec()
    }
}

fn encode_der_tlv(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + value.len());
    out.push(tag);
    if value.len() < 128 {
        #[allow(clippy::cast_possible_truncation)]
        out.push(value.len() as u8);
    } else {
        let len_u32 = u32::try_from(value.len()).unwrap_or(u32::MAX);
        let len_bytes = len_u32.to_be_bytes();
        let first_nz = len_bytes.iter().position(|&b| b != 0).unwrap_or(3);
        let count = 4 - first_nz;
        #[allow(clippy::cast_possible_truncation)]
        out.push(0x80 | (count as u8));
        out.extend_from_slice(&len_bytes[first_nz..]);
    }
    out.extend_from_slice(value);
    out
}

fn parse_der_tlv(data: &[u8], expected_tag: u8, offset: usize) -> AppResult<(&[u8], usize)> {
    if offset + 2 > data.len() || data[offset] != expected_tag {
        return Err(AppError::bad_request("DER inválido"));
    }
    let first_len = data[offset + 1];
    let (len, hdr_len) = if (first_len & 0x80) == 0 {
        (usize::from(first_len), 2)
    } else {
        let count = usize::from(first_len & 0x7f);
        if count == 0 || count > 4 || offset + 2 + count > data.len() {
            return Err(AppError::bad_request("Comprimento DER inválido"));
        }
        let mut val = 0usize;
        for i in 0..count {
            val = (val << 8) | usize::from(data[offset + 2 + i]);
        }
        (val, 2 + count)
    };
    if offset + hdr_len + len > data.len() {
        return Err(AppError::bad_request("DER truncado"));
    }
    Ok((
        &data[offset + hdr_len..offset + hdr_len + len],
        hdr_len + len,
    ))
}

fn parse_coord(int_bytes: &[u8]) -> AppResult<[u8; 32]> {
    let stripped = int_bytes.strip_prefix(&[0x00]).unwrap_or(int_bytes);
    if stripped.len() > 32 {
        return Err(AppError::bad_request("Coordenada P-256 excede 32 bytes"));
    }
    let mut out = [0u8; 32];
    out[32 - stripped.len()..].copy_from_slice(stripped);
    Ok(out)
}

fn parse_ts_canonical_public_key(data: &[u8]) -> AppResult<([u8; 32], [u8; 32])> {
    let (seq, _) = parse_der_tlv(data, 0x30, 0)?;
    let (_, c1) = parse_der_tlv(seq, 0x03, 0)?;
    let (_, c2) = parse_der_tlv(seq, 0x02, c1)?;
    let (x_raw, c3) = parse_der_tlv(seq, 0x02, c1 + c2)?;
    let (y_raw, _) = parse_der_tlv(seq, 0x02, c1 + c2 + c3)?;
    Ok((parse_coord(x_raw)?, parse_coord(y_raw)?))
}

fn parse_ts_legacy_public_key(data: &[u8]) -> AppResult<([u8; 32], [u8; 32])> {
    let (seq, _) = parse_der_tlv(data, 0x30, 0)?;
    let (x_raw, c1) = parse_der_tlv(seq, 0x02, 0)?;
    let (y_raw, _) = parse_der_tlv(seq, 0x02, c1)?;
    Ok((parse_coord(x_raw)?, parse_coord(y_raw)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_known_scalar_public_key_signature_and_ecdh_wire_values() {
        let first = TsIdentity::parse("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAE=:0").unwrap();
        let second = TsIdentity::parse("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAI=:0").unwrap();
        assert_eq!(
            first.public_key_base64(),
            "MEsDAgcAAgEgAiBrF9Hy4SxCR/i85uVjpEDydwN9gS3rM6D0oTlF2JjClgIgT+NC4v4af5uO5+tKfA+eFivOM1drMV7Oy7ZAaDe/UfU="
        );
        let der = |identity: &TsIdentity| {
            base64::engine::general_purpose::STANDARD
                .decode(identity.public_key_base64())
                .unwrap()
        };
        let shared = first.ecdh_sha1(&der(&second)).unwrap();
        assert_eq!(
            hex::encode(shared),
            "b59d61fedc3b7a1ee22fde1780a595225e1d9843"
        );
        assert_eq!(second.ecdh_sha1(&der(&first)).unwrap(), shared);
        let signature = first.sign_sha256(b"protocol compatibility");
        assert!(verify_server_signature(
            &der(&first),
            b"protocol compatibility",
            &signature
        ));
        assert!(!verify_server_signature(
            &der(&first),
            b"modified message",
            &signature
        ));
        assert!(!verify_server_signature(
            &der(&second),
            b"protocol compatibility",
            &signature
        ));
    }

    #[test]
    fn generates_upgrades_and_roundtrips_identity_and_pubkey() {
        let id = TsIdentity::generate(8);
        assert!(id.security_level() >= 8);

        let exported = id.export();
        let parsed = TsIdentity::parse(&exported).expect("parse");
        assert_eq!(parsed.public_key_base64(), id.public_key_base64());

        let pub_der = base64::engine::general_purpose::STANDARD
            .decode(id.public_key_base64())
            .expect("b64");
        let sig = id.sign_sha256(b"hello teamspeak 6");
        assert!(verify_server_signature(
            &pub_der,
            b"hello teamspeak 6",
            &sig
        ));
    }
}
