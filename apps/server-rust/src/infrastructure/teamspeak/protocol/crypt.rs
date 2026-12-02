use std::collections::HashMap;

use base64::Engine;
use num_bigint::BigUint;
use rand::RngCore;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::infrastructure::teamspeak::protocol::eax::{EAX_TAG_SIZE, Eax};
use crate::infrastructure::teamspeak::protocol::identity::{TsIdentity, verify_server_signature};
use crate::infrastructure::teamspeak::protocol::license::{
    derive_license_chain_key, get_shared_secret2,
};
use crate::shared::error::{AppError, AppResult};

pub const INIT1_PACKET_TYPE: u8 = 8;
pub const INIT1_MAC: [u8; 8] = *b"TS3INIT1";
pub const MAX_RSA_CHALLENGE_LEVEL: u32 = 4_000_000;
const DUMMY_KEY: [u8; 16] = *b"c:\\windows\\syste";
const DUMMY_NONCE: [u8; 16] = *b"m\\firewall32.cpl";

type KeyNonceCache = HashMap<(bool, u8, u32), ([u8; 16], [u8; 16])>;

pub struct TsCrypt {
    pub identity: TsIdentity,
    iv_struct: Vec<u8>,
    fake_signature: [u8; EAX_TAG_SIZE],
    alpha: [u8; 10],
    alpha_ready: bool,
    crypto_complete: bool,
    key_cache: KeyNonceCache,
}

impl TsCrypt {
    pub fn new(identity: TsIdentity) -> Self {
        Self {
            identity,
            iv_struct: Vec::new(),
            fake_signature: [0u8; EAX_TAG_SIZE],
            alpha: [0u8; 10],
            alpha_ready: false,
            crypto_complete: false,
            key_cache: HashMap::new(),
        }
    }

    pub const fn crypto_init_complete(&self) -> bool {
        self.crypto_complete
    }

    pub fn new_alpha(&mut self) -> [u8; 10] {
        rand::rng().fill_bytes(&mut self.alpha);
        self.alpha_ready = true;
        self.alpha
    }

    pub fn solve_rsa_challenge(data: &[u8], offset: usize, level: u32) -> AppResult<[u8; 64]> {
        if level > MAX_RSA_CHALLENGE_LEVEL {
            return Err(AppError::bad_request(
                "Desafio RSA do servidor excede o limite",
            ));
        }
        if offset + 128 > data.len() {
            return Err(AppError::bad_request("Desafio RSA truncado"));
        }
        let mut y = BigUint::from_bytes_be(&data[offset..offset + 64]);
        let n = BigUint::from_bytes_be(&data[offset + 64..offset + 128]);
        if n == BigUint::from(0u8) {
            return Err(AppError::bad_request("Módulo RSA zero"));
        }
        for _ in 0..level {
            y = (&y * &y) % &n;
        }
        let raw = y.to_bytes_be();
        let mut out = [0u8; 64];
        if raw.len() <= 64 {
            out[64 - raw.len()..].copy_from_slice(&raw);
        } else {
            out.copy_from_slice(&raw[raw.len() - 64..]);
        }
        Ok(out)
    }

    pub fn init_crypto_p256(
        &mut self,
        alpha_b64: &str,
        beta_b64: &str,
        omega_b64: &str,
    ) -> AppResult<()> {
        let b64 = base64::engine::general_purpose::STANDARD;
        let alpha = b64
            .decode(alpha_b64)
            .map_err(|_| AppError::bad_request("alpha base64 inválido"))?;
        let beta = b64
            .decode(beta_b64)
            .map_err(|_| AppError::bad_request("beta base64 inválido"))?;
        let omega = b64
            .decode(omega_b64)
            .map_err(|_| AppError::bad_request("omega base64 inválido"))?;

        let shared = self.identity.ecdh_sha1(&omega)?;
        self.set_shared_secret(&alpha, &beta, &shared)
    }

    pub fn init_crypto_ed25519(
        &mut self,
        license_b64: &str,
        omega_b64: &str,
        proof_b64: &str,
        beta_b64: &str,
        temp_private_key: &[u8; 32],
    ) -> AppResult<()> {
        if !self.alpha_ready {
            return Err(AppError::bad_request(
                "initivexpand2 recebido antes de clientinitiv",
            ));
        }
        let b64 = base64::engine::general_purpose::STANDARD;
        let license = b64
            .decode(license_b64)
            .map_err(|_| AppError::bad_request("license base64 inválida"))?;
        let omega = b64
            .decode(omega_b64)
            .map_err(|_| AppError::bad_request("omega base64 inválida"))?;
        let proof = b64
            .decode(proof_b64)
            .map_err(|_| AppError::bad_request("proof base64 inválida"))?;
        let beta = b64
            .decode(beta_b64)
            .map_err(|_| AppError::bad_request("beta base64 inválida"))?;

        if !verify_server_signature(&omega, &license, &proof) {
            return Err(AppError::bad_request(
                "Assinatura da licença do servidor TeamSpeak inválida",
            ));
        }

        let license_key = derive_license_chain_key(&license)?;
        let shared = get_shared_secret2(&license_key, temp_private_key)?;
        let alpha = self.alpha;
        self.set_shared_secret(&alpha, &beta, &shared)
    }

    pub fn set_shared_secret(
        &mut self,
        alpha: &[u8],
        beta: &[u8],
        shared_key: &[u8],
    ) -> AppResult<()> {
        if alpha.len() != 10 || beta.is_empty() || 10 + beta.len() > shared_key.len() {
            return Err(AppError::bad_request(
                "Tamanhos incompatíveis de alpha, beta e segredo compartilhado",
            ));
        }
        let mut iv = vec![0u8; 10 + beta.len()];
        for i in 0..10 {
            iv[i] = shared_key[i] ^ alpha[i];
        }
        for i in 0..beta.len() {
            iv[10 + i] = shared_key[10 + i] ^ beta[i];
        }
        self.key_cache.clear();
        let digest = Sha1::digest(&iv);
        self.fake_signature.copy_from_slice(&digest[..EAX_TAG_SIZE]);
        self.iv_struct = iv;
        self.crypto_complete = true;
        Ok(())
    }

    pub fn encrypt(
        &mut self,
        packet_type: u8,
        packet_id: u16,
        generation_id: u32,
        header: &[u8],
        plaintext: &[u8],
        dummy: bool,
        unencrypted: bool,
    ) -> AppResult<(Vec<u8>, [u8; EAX_TAG_SIZE])> {
        if packet_type == INIT1_PACKET_TYPE {
            return Ok((plaintext.to_vec(), INIT1_MAC));
        }
        if unencrypted {
            return Ok((plaintext.to_vec(), self.fake_signature));
        }
        let (key, nonce) =
            self.get_key_nonce(false, packet_id, generation_id, packet_type, dummy)?;
        let eax = Eax::new(&key);
        Ok(eax.encrypt(&nonce, header, plaintext))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn decrypt(
        &mut self,
        packet_type: u8,
        packet_id: u16,
        generation_id: u32,
        header: &[u8],
        ciphertext: &[u8],
        tag: &[u8],
        dummy: bool,
        unencrypted: bool,
    ) -> AppResult<Vec<u8>> {
        if packet_type == INIT1_PACKET_TYPE {
            return Ok(ciphertext.to_vec());
        }
        if unencrypted {
            if tag.len() < EAX_TAG_SIZE
                || !bool::from(tag[..EAX_TAG_SIZE].ct_eq(&self.fake_signature))
            {
                return Err(AppError::bad_request("Fake signature inválida"));
            }
            return Ok(ciphertext.to_vec());
        }
        let (key, nonce) =
            self.get_key_nonce(true, packet_id, generation_id, packet_type, dummy)?;
        let eax = Eax::new(&key);
        eax.decrypt(&nonce, header, ciphertext, tag)
    }

    fn get_key_nonce(
        &mut self,
        from_server: bool,
        packet_id: u16,
        generation_id: u32,
        packet_type: u8,
        dummy: bool,
    ) -> AppResult<([u8; 16], [u8; 16])> {
        if dummy {
            return Ok((DUMMY_KEY, DUMMY_NONCE));
        }
        if !self.crypto_complete {
            return Err(AppError::bad_request(
                "Chave de sessão indisponível antes da inicialização criptográfica",
            ));
        }
        let cache_key = (from_server, packet_type & 0x0f, generation_id);
        let (mut key, nonce) = if let Some(&cached) = self.key_cache.get(&cache_key) {
            cached
        } else {
            let mut input = Vec::with_capacity(6 + self.iv_struct.len());
            input.push(if from_server { 0x30 } else { 0x31 });
            input.push(packet_type & 0x0f);
            input.extend_from_slice(&generation_id.to_be_bytes());
            input.extend_from_slice(&self.iv_struct);
            let hash = Sha256::digest(&input);
            let mut k = [0u8; 16];
            let mut n = [0u8; 16];
            k.copy_from_slice(&hash[..16]);
            n.copy_from_slice(&hash[16..32]);
            self.key_cache.insert(cache_key, (k, n));
            (k, n)
        };
        key[0] ^= (packet_id >> 8) as u8;
        key[1] ^= (packet_id & 0xff) as u8;
        Ok((key, nonce))
    }
}
