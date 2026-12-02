use crate::shared::error::{AppError, AppResult};

const TABLE_SIZE: usize = 4096;
const MAX_DECOMPRESSED_SIZE: usize = 1 << 20;
const MAX_EXPANSION: usize = 128;

/// `QuickLZ` level-1 decompressor matching `TeamSpeak` 3 / 6 compressed command packets.
#[allow(clippy::too_many_lines)]
pub fn decompress(data: &[u8]) -> AppResult<Vec<u8>> {
    let (header_len, decompressed_size, flags) = parse_header(data)?;

    if (flags & 0x01) == 0 {
        if header_len + decompressed_size > data.len() {
            return Err(AppError::bad_request("QuickLZ: bloco armazenado truncado"));
        }
        return Ok(data[header_len..header_len + decompressed_size].to_vec());
    }

    if decompressed_size > (data.len() - header_len).saturating_mul(MAX_EXPANSION) {
        return Err(AppError::bad_request("QuickLZ: razão de expansão inválida"));
    }

    let mut dest = vec![0u8; decompressed_size];
    let mut hashtable = vec![0usize; TABLE_SIZE];
    let mut control: u32 = 1;
    let mut src_pos = header_len;
    let mut dst_pos: usize = 0;
    let mut next_hashed: usize = 0;

    while dst_pos < decompressed_size {
        if control == 1 {
            if src_pos + 4 > data.len() {
                return Err(AppError::bad_request("QuickLZ: fim inesperado (control)"));
            }
            control = u32::from_le_bytes([
                data[src_pos],
                data[src_pos + 1],
                data[src_pos + 2],
                data[src_pos + 3],
            ]);
            src_pos += 4;
        }

        if (control & 1) != 0 {
            control >>= 1;
            if src_pos + 2 > data.len() {
                return Err(AppError::bad_request("QuickLZ: fim inesperado (ref)"));
            }
            let b1 = usize::from(data[src_pos]);
            let b2 = usize::from(data[src_pos + 1]);
            src_pos += 2;

            let hash = (b1 >> 4) | (b2 << 4);
            let mut matchlen = b1 & 0x0f;
            if matchlen != 0 {
                matchlen += 2;
            } else {
                if src_pos >= data.len() {
                    return Err(AppError::bad_request("QuickLZ: fim inesperado (len)"));
                }
                matchlen = usize::from(data[src_pos]);
                src_pos += 1;
            }

            let offset = hashtable[hash];
            if offset >= dst_pos || dst_pos + matchlen > dest.len() {
                return Err(AppError::bad_request("QuickLZ: back-reference inválida"));
            }
            for i in 0..matchlen {
                dest[dst_pos] = dest[offset + i];
                dst_pos += 1;
            }
            let end = dst_pos + 1 - matchlen;
            update_hashtable(&dest, &mut hashtable, &mut next_hashed, end);
            next_hashed = dst_pos;
        } else {
            let threshold = decompressed_size.max(10) - 10;
            if dst_pos >= threshold {
                while dst_pos < decompressed_size {
                    if control == 1 {
                        if src_pos + 4 > data.len() {
                            return Err(AppError::bad_request("QuickLZ: fim inesperado (tail)"));
                        }
                        control = u32::from_le_bytes([
                            data[src_pos],
                            data[src_pos + 1],
                            data[src_pos + 2],
                            data[src_pos + 3],
                        ]);
                        src_pos += 4;
                    }
                    if src_pos >= data.len() {
                        return Err(AppError::bad_request("QuickLZ: fim inesperado (lit tail)"));
                    }
                    dest[dst_pos] = data[src_pos];
                    dst_pos += 1;
                    src_pos += 1;
                    control >>= 1;
                }
                break;
            }
            if src_pos >= data.len() {
                return Err(AppError::bad_request("QuickLZ: fim inesperado (literal)"));
            }
            dest[dst_pos] = data[src_pos];
            dst_pos += 1;
            src_pos += 1;
            control >>= 1;

            let end = dst_pos.saturating_sub(2);
            update_hashtable(&dest, &mut hashtable, &mut next_hashed, end);
            if next_hashed < end {
                next_hashed = end;
            }
        }
    }

    if dst_pos != decompressed_size {
        return Err(AppError::bad_request(
            "QuickLZ: bloco terminou antes do esperado",
        ));
    }
    Ok(dest)
}

fn update_hashtable(dest: &[u8], hashtable: &mut [usize], next_hashed: &mut usize, end: usize) {
    while *next_hashed < end {
        if *next_hashed + 3 > dest.len() {
            break;
        }
        let v = u32::from(dest[*next_hashed])
            | (u32::from(dest[*next_hashed + 1]) << 8)
            | (u32::from(dest[*next_hashed + 2]) << 16);
        let hash = (((v >> 12) ^ v) & 0xfff) as usize;
        hashtable[hash] = *next_hashed;
        *next_hashed += 1;
    }
}

fn parse_header(data: &[u8]) -> AppResult<(usize, usize, u8)> {
    if data.len() < 3 {
        return Err(AppError::bad_request("QuickLZ: cabeçalho muito curto"));
    }
    let flags = data[0];
    let level = (flags >> 2) & 0x03;
    if level != 1 {
        return Err(AppError::bad_request("QuickLZ: apenas nível 1 é suportado"));
    }
    let long = (flags & 0x02) != 0;
    let header_len = if long { 9 } else { 3 };
    if data.len() < header_len {
        return Err(AppError::bad_request(
            "QuickLZ: dados menores que o cabeçalho",
        ));
    }
    let decompressed_size = if long {
        u32::from_le_bytes([data[5], data[6], data[7], data[8]]) as usize
    } else {
        usize::from(data[2])
    };
    if decompressed_size > MAX_DECOMPRESSED_SIZE {
        return Err(AppError::bad_request(
            "QuickLZ: tamanho descomprimido excede 1 MiB",
        ));
    }
    Ok((header_len, decompressed_size, flags))
}
