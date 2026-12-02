use aes::Aes128;
use aes::cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray};
use subtle::ConstantTimeEq;

use crate::shared::error::{AppError, AppResult};

pub const EAX_TAG_SIZE: usize = 8;
const BLOCK_SIZE: usize = 16;
const RB: [u8; BLOCK_SIZE] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x87];

/// AES-128-EAX AEAD (64-bit tag) matching `TeamSpeak` 3 / 6 wire encryption.
pub struct Eax {
    cipher: Aes128,
    k1: [u8; BLOCK_SIZE],
    k2: [u8; BLOCK_SIZE],
}

impl Eax {
    pub fn new(key: &[u8; 16]) -> Self {
        let cipher = Aes128::new(GenericArray::from_slice(key));
        let (k1, k2) = generate_subkeys(&cipher);
        Self { cipher, k1, k2 }
    }

    pub fn encrypt(
        &self,
        nonce: &[u8],
        header: &[u8],
        plaintext: &[u8],
    ) -> (Vec<u8>, [u8; EAX_TAG_SIZE]) {
        let n_star = self.omac(0, nonce);
        let h_star = self.omac(1, header);
        let ciphertext = self.aes_ctr(&n_star, plaintext);
        let c_star = self.omac(2, &ciphertext);

        let mut tag = [0u8; EAX_TAG_SIZE];
        for i in 0..EAX_TAG_SIZE {
            tag[i] = n_star[i] ^ h_star[i] ^ c_star[i];
        }
        (ciphertext, tag)
    }

    pub fn decrypt(
        &self,
        nonce: &[u8],
        header: &[u8],
        ciphertext: &[u8],
        tag: &[u8],
    ) -> AppResult<Vec<u8>> {
        if tag.len() < EAX_TAG_SIZE {
            return Err(AppError::bad_request("EAX tag muito curta"));
        }
        let n_star = self.omac(0, nonce);
        let h_star = self.omac(1, header);
        let c_star = self.omac(2, ciphertext);

        let mut expected = [0u8; EAX_TAG_SIZE];
        for i in 0..EAX_TAG_SIZE {
            expected[i] = n_star[i] ^ h_star[i] ^ c_star[i];
        }
        if !bool::from(expected.ct_eq(&tag[..EAX_TAG_SIZE])) {
            return Err(AppError::bad_request("EAX tag inválida"));
        }
        Ok(self.aes_ctr(&n_star, ciphertext))
    }

    fn omac(&self, tag_byte: u8, data: &[u8]) -> [u8; BLOCK_SIZE] {
        let mut input = Vec::with_capacity(BLOCK_SIZE + data.len());
        input.extend_from_slice(&[0u8; BLOCK_SIZE - 1]);
        input.push(tag_byte);
        input.extend_from_slice(data);
        self.cmac(&input)
    }

    fn cmac(&self, message: &[u8]) -> [u8; BLOCK_SIZE] {
        let num_blocks = message.len().div_ceil(BLOCK_SIZE).max(1);
        let last_complete = !message.is_empty() && message.len().is_multiple_of(BLOCK_SIZE);

        let mut state = [0u8; BLOCK_SIZE];
        for block_idx in 0..num_blocks {
            let start = block_idx * BLOCK_SIZE;
            let mut block = [0u8; BLOCK_SIZE];
            let end = (start + BLOCK_SIZE).min(message.len());
            if start < end {
                block[..(end - start)].copy_from_slice(&message[start..end]);
            }
            if block_idx + 1 == num_blocks {
                if last_complete {
                    xor_in_place(&mut block, &self.k1);
                } else {
                    block[end - start] = 0x80;
                    xor_in_place(&mut block, &self.k2);
                }
            }
            xor_in_place(&mut state, &block);
            let mut ga = GenericArray::from(state);
            self.cipher.encrypt_block(&mut ga);
            state.copy_from_slice(&ga);
        }
        state
    }

    fn aes_ctr(&self, iv: &[u8; BLOCK_SIZE], data: &[u8]) -> Vec<u8> {
        let mut counter = *iv;
        let mut out = Vec::with_capacity(data.len());
        for chunk in data.chunks(BLOCK_SIZE) {
            let mut ks = GenericArray::from(counter);
            self.cipher.encrypt_block(&mut ks);
            for (b, k) in chunk.iter().zip(ks.iter()) {
                out.push(b ^ k);
            }
            increment_be(&mut counter);
        }
        out
    }
}

fn generate_subkeys(cipher: &Aes128) -> ([u8; BLOCK_SIZE], [u8; BLOCK_SIZE]) {
    let mut l = GenericArray::from([0u8; BLOCK_SIZE]);
    cipher.encrypt_block(&mut l);
    let mut l_arr = [0u8; BLOCK_SIZE];
    l_arr.copy_from_slice(&l);

    let mut k1 = shift_left_1(&l_arr);
    if (l_arr[0] & 0x80) != 0 {
        xor_in_place(&mut k1, &RB);
    }
    let mut k2 = shift_left_1(&k1);
    if (k1[0] & 0x80) != 0 {
        xor_in_place(&mut k2, &RB);
    }
    (k1, k2)
}

fn xor_in_place(dst: &mut [u8; BLOCK_SIZE], src: &[u8; BLOCK_SIZE]) {
    for (d, s) in dst.iter_mut().zip(src.iter()) {
        *d ^= *s;
    }
}

fn shift_left_1(input: &[u8; BLOCK_SIZE]) -> [u8; BLOCK_SIZE] {
    let mut out = [0u8; BLOCK_SIZE];
    let mut carry = 0u8;
    for i in (0..BLOCK_SIZE).rev() {
        out[i] = (input[i] << 1) | carry;
        carry = input[i] >> 7;
    }
    out
}

fn increment_be(counter: &mut [u8; BLOCK_SIZE]) {
    for byte in counter.iter_mut().rev() {
        let (next, overflow) = byte.overflowing_add(1);
        *byte = next;
        if !overflow {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_aes_128_eax_and_rejects_tampering() {
        let key = *b"c:\\windows\\syste";
        let nonce = *b"m\\firewall32.cpl";
        let header = [0x00, 0x01, 0x00, 0x02, 0x02];
        let plaintext = b"clientinit client_nickname=SoundBot";

        let eax = Eax::new(&key);
        let (ct, tag) = eax.encrypt(&nonce, &header, plaintext);
        let pt = eax.decrypt(&nonce, &header, &ct, &tag).expect("decrypt");
        assert_eq!(pt, plaintext);

        let mut bad_tag = tag;
        bad_tag[0] ^= 0xff;
        assert!(eax.decrypt(&nonce, &header, &ct, &bad_tag).is_err());
    }
}
