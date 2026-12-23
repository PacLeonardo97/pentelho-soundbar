//! `TeamSpeak` session packet handling and handshake.
use super::{
    AppError, AppResult, Digest, Engine, FLAG_COMPRESSED, FLAG_FRAGMENTED, FLAG_NEW_PROTOCOL,
    FLAG_UNENCRYPTED, INIT_VERSION, INIT1_PACKET_TYPE, Instant, PT_ACK, PT_ACK_LOW, PT_COMMAND,
    PT_COMMAND_LOW, PT_PING, PT_PONG, PT_VOICE, PT_VOICE_WHISPER, PendingResend, SessionState,
    Sha1, TsChannel, TsCrypt, TsLiveEvent, TsUser, build_client_init_command, build_init1_start,
    escape_ts, generate_temporary_key, parse_query_rows, parse_s2c_voice_packet,
    parse_stream_notification, quicklz,
};

impl SessionState {
    pub(super) fn fail_handshake(&mut self, err: AppError) {
        if let Some(tx) = self.connected_tx.take() {
            let _ = tx.send(Err(err));
        }
    }

    pub(super) async fn send_init1(&mut self, payload: &[u8]) -> AppResult<()> {
        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&101u16.to_be_bytes());
        header[2..4].copy_from_slice(&0u16.to_be_bytes());
        header[4] = INIT1_PACKET_TYPE;

        let (ct, mac) =
            self.crypt
                .encrypt(INIT1_PACKET_TYPE, 101, 0, &header, payload, false, true)?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.last_init_datagram = Some(dgram.clone());
        self.socket.send(&dgram).await?;
        Ok(())
    }

    pub(super) async fn send_command(
        &mut self,
        pt: u8,
        payload: &[u8],
        dummy: bool,
    ) -> AppResult<()> {
        const MAX_CHUNK: usize = 487;
        let mut pos = 0usize;
        let mut first = true;

        while pos < payload.len() || (payload.is_empty() && first) {
            let end = (pos + MAX_CHUNK).min(payload.len());
            let last = end == payload.len();
            let flags = if first == last { 0 } else { FLAG_FRAGMENTED };
            let chunk = &payload[pos..end];

            let idx = usize::from(pt);
            let id = self.next_id[idx];
            let generation = self.send_gen[idx];
            self.next_id[idx] = id.wrapping_add(1);
            if self.next_id[idx] == 0 {
                self.send_gen[idx] = self.send_gen[idx].wrapping_add(1);
            }

            let mut header = [0u8; 5];
            header[0..2].copy_from_slice(&id.to_be_bytes());
            header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
            header[4] = pt | flags | FLAG_NEW_PROTOCOL;

            let (ct, mac) = self
                .crypt
                .encrypt(pt, id, generation, &header, chunk, dummy, false)?;
            tracing::debug!(
                pt,
                id,
                flags = format_args!("{:#04x}", header[4]),
                dummy,
                chunk_len = chunk.len(),
                preview = %String::from_utf8_lossy(&chunk[..chunk.len().min(40)]),
                "ts send command"
            );
            let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
            dgram.extend_from_slice(&mac);
            dgram.extend_from_slice(&header);
            dgram.extend_from_slice(&ct);
            self.socket.send(&dgram).await?;
            self.pending_acks.insert(
                (pt, id),
                PendingResend {
                    raw_datagram: dgram,
                    last_sent: Instant::now(),
                },
            );

            pos = end;
            first = false;
        }
        Ok(())
    }

    pub(super) async fn send_ack(&mut self, ack_type: u8, packet_id: u16) -> AppResult<()> {
        let idx = usize::from(ack_type);
        let id = self.next_id[idx];
        let generation = self.send_gen[idx];
        self.next_id[idx] = id.wrapping_add(1);
        if self.next_id[idx] == 0 {
            self.send_gen[idx] = self.send_gen[idx].wrapping_add(1);
        }

        let payload = packet_id.to_be_bytes();
        let unencrypted = self.crypt.crypto_init_complete();
        let dummy = !unencrypted;
        let type_flagged = if unencrypted {
            ack_type | FLAG_UNENCRYPTED
        } else {
            ack_type
        };

        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&id.to_be_bytes());
        header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
        header[4] = type_flagged;

        let (ct, mac) = self.crypt.encrypt(
            ack_type,
            id,
            generation,
            &header,
            &payload,
            dummy,
            unencrypted,
        )?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.socket.send(&dgram).await?;
        Ok(())
    }

    pub(super) async fn send_ping(&mut self) -> AppResult<()> {
        let idx = usize::from(PT_PING);
        let id = self.next_id[idx];
        let generation = self.send_gen[idx];
        self.next_id[idx] = id.wrapping_add(1);
        if self.next_id[idx] == 0 {
            self.send_gen[idx] = self.send_gen[idx].wrapping_add(1);
        }
        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&id.to_be_bytes());
        header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
        header[4] = PT_PING | FLAG_UNENCRYPTED;
        let (ct, mac) = self
            .crypt
            .encrypt(PT_PING, id, generation, &header, &[], false, true)?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.socket.send(&dgram).await?;
        Ok(())
    }

    pub(super) async fn send_pong(&mut self, ping_id: u16) -> AppResult<()> {
        let idx = usize::from(PT_PONG);
        let id = self.next_id[idx];
        let generation = self.send_gen[idx];
        self.next_id[idx] = id.wrapping_add(1);
        let payload = ping_id.to_be_bytes();
        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&id.to_be_bytes());
        header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
        header[4] = PT_PONG | FLAG_UNENCRYPTED;
        let (ct, mac) = self
            .crypt
            .encrypt(PT_PONG, id, generation, &header, &payload, false, true)?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.socket.send(&dgram).await?;
        Ok(())
    }

    pub(super) async fn send_voice_frame(&mut self, frame: &[u8], codec: u8) -> AppResult<()> {
        let idx = usize::from(PT_VOICE);
        let id = self.next_id[idx];
        let generation = self.send_gen[idx];
        self.next_id[idx] = id.wrapping_add(1);
        if self.next_id[idx] == 0 {
            self.send_gen[idx] = self.send_gen[idx].wrapping_add(1);
        }
        let mut payload = Vec::with_capacity(3 + frame.len());
        payload.extend_from_slice(&id.to_be_bytes());
        payload.push(codec);
        payload.extend_from_slice(frame);

        let mut header = [0u8; 5];
        header[0..2].copy_from_slice(&id.to_be_bytes());
        header[2..4].copy_from_slice(&self.client_id.to_be_bytes());
        header[4] = PT_VOICE | FLAG_UNENCRYPTED;
        let (ct, mac) = self
            .crypt
            .encrypt(PT_VOICE, id, generation, &header, &payload, false, true)?;
        let mut dgram = Vec::with_capacity(8 + 5 + ct.len());
        dgram.extend_from_slice(&mac);
        dgram.extend_from_slice(&header);
        dgram.extend_from_slice(&ct);
        self.socket.send(&dgram).await?;
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    pub(super) async fn handle_datagram(&mut self, raw: &[u8]) -> AppResult<()> {
        let mac = &raw[..8];
        let header = &raw[8..11];
        let packet_id = u16::from_be_bytes([header[0], header[1]]);
        let type_flagged = header[2];
        let pt = type_flagged & 0x0f;
        let flags = type_flagged & 0xf0;
        let unencrypted = (flags & FLAG_UNENCRYPTED) != 0;
        let body = &raw[11..];
        tracing::debug!(
            pt,
            flags = format_args!("{flags:#04x}"),
            packet_id,
            body_len = body.len(),
            "ts recv datagram"
        );

        if pt == INIT1_PACKET_TYPE {
            return self.handle_init1(body).await;
        }

        let generation = match pt {
            PT_COMMAND => self.recv_gen_cmd,
            PT_COMMAND_LOW => self.recv_gen_low,
            PT_VOICE | PT_VOICE_WHISPER => {
                if let Some(prev) = self.last_voice_packet_id
                    && prev > 60_000
                    && packet_id < 5_000
                {
                    self.recv_gen_voice = self.recv_gen_voice.wrapping_add(1);
                }
                self.last_voice_packet_id = Some(packet_id);
                self.recv_gen_voice
            }
            _ => 0,
        };
        let dummy = !self.crypt.crypto_init_complete();
        let plaintext = self
            .crypt
            .decrypt(
                pt,
                packet_id,
                generation,
                header,
                body,
                mac,
                dummy,
                unencrypted,
            )
            .or_else(|_| {
                // Fallback to dummy key for early ACKs (like clientek ACK).
                self.crypt.decrypt(
                    pt,
                    packet_id,
                    generation,
                    header,
                    body,
                    mac,
                    true,
                    unencrypted,
                )
            })?;

        match pt {
            PT_ACK | PT_ACK_LOW if plaintext.len() >= 2 => {
                let acked = u16::from_be_bytes([plaintext[0], plaintext[1]]);
                let cmd_pt = if pt == PT_ACK {
                    PT_COMMAND
                } else {
                    PT_COMMAND_LOW
                };
                self.pending_acks.remove(&(cmd_pt, acked));
            }
            PT_PING => {
                self.send_pong(packet_id).await?;
            }
            PT_COMMAND | PT_COMMAND_LOW => {
                let ack_pt = if pt == PT_COMMAND { PT_ACK } else { PT_ACK_LOW };
                self.send_ack(ack_pt, packet_id).await?;
                self.enqueue_command_packet(pt, packet_id, flags, plaintext)
                    .await?;
            }
            PT_VOICE | PT_VOICE_WHISPER => {
                if let Some(pkt) = parse_s2c_voice_packet(&plaintext)
                    && pkt.client_id != self.client_id
                    && let Some(ref tx) = self.voice_tx
                    && tx.try_send(pkt).is_err()
                {
                    self.voice_dropped_packets = self.voice_dropped_packets.saturating_add(1);
                    if self.voice_dropped_packets.is_multiple_of(50) {
                        tracing::warn!(
                            dropped = self.voice_dropped_packets,
                            "bounded TeamSpeak voice receive queue full; dropping voice packets to protect protocol ACKs"
                        );
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) async fn handle_init1(&mut self, body: &[u8]) -> AppResult<()> {
        if body.is_empty() {
            return Ok(());
        }
        match body[0] {
            0x7f => {
                let start = build_init1_start();
                self.send_init1(&start).await?;
            }
            1 if body.len() == 21 => {
                let mut resp = Vec::with_capacity(25);
                resp.extend_from_slice(&INIT_VERSION.to_be_bytes());
                resp.push(0x02);
                resp.extend_from_slice(&body[1..21]);
                self.send_init1(&resp).await?;
            }
            3 if body.len() == 233 => {
                if let Some(cached) = self.answered_init3.clone() {
                    self.send_init1(&cached).await?;
                    return Ok(());
                }
                let level = u32::from_be_bytes([body[129], body[130], body[131], body[132]]);
                let y = TsCrypt::solve_rsa_challenge(body, 1, level)?;
                let alpha = self.crypt.new_alpha();
                let alpha_b64 = base64::engine::general_purpose::STANDARD.encode(alpha);
                let omega_b64 = self.crypt.identity.public_key_base64();
                let cmd = format!(
                    "clientinitiv alpha={} omega={} ot=1 ip=",
                    escape_ts(&alpha_b64),
                    escape_ts(&omega_b64),
                );
                let mut resp = Vec::with_capacity(5 + 232 + 64 + cmd.len());
                resp.extend_from_slice(&INIT_VERSION.to_be_bytes());
                resp.push(0x04);
                resp.extend_from_slice(&body[1..233]);
                resp.extend_from_slice(&y);
                resp.extend_from_slice(cmd.as_bytes());
                self.answered_init3 = Some(resp.clone());
                self.send_init1(&resp).await?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) async fn enqueue_command_packet(
        &mut self,
        pt: u8,
        packet_id: u16,
        flags: u8,
        data: Vec<u8>,
    ) -> AppResult<()> {
        let is_low = pt == PT_COMMAND_LOW;
        if is_low {
            self.low_queue.insert(packet_id, (flags, data));
        } else {
            self.cmd_queue.insert(packet_id, (flags, data));
        }

        loop {
            let next_id = if is_low {
                self.recv_next_low
            } else {
                self.recv_next_cmd
            };
            let removed = if is_low {
                self.low_queue.remove(&next_id)
            } else {
                self.cmd_queue.remove(&next_id)
            };
            let Some((pkt_flags, pkt_data)) = removed else {
                break;
            };
            if is_low {
                self.recv_next_low = next_id.wrapping_add(1);
                if self.recv_next_low == 0 {
                    self.recv_gen_low = self.recv_gen_low.wrapping_add(1);
                }
            } else {
                self.recv_next_cmd = next_id.wrapping_add(1);
                if self.recv_next_cmd == 0 {
                    self.recv_gen_cmd = self.recv_gen_cmd.wrapping_add(1);
                }
            }

            let is_frag = (pkt_flags & FLAG_FRAGMENTED) != 0;
            let is_comp = (pkt_flags & FLAG_COMPRESSED) != 0;
            let (frag_buf, frag_comp) = if is_low {
                (&mut self.low_frag, &mut self.low_frag_compressed)
            } else {
                (&mut self.cmd_frag, &mut self.cmd_frag_compressed)
            };

            let assembled = if !frag_buf.is_empty() {
                frag_buf.extend_from_slice(&pkt_data);
                if is_frag {
                    let full = std::mem::take(frag_buf);
                    let was_comp = *frag_comp;
                    *frag_comp = false;
                    Some((full, was_comp))
                } else {
                    None
                }
            } else if is_frag {
                frag_buf.extend_from_slice(&pkt_data);
                *frag_comp = is_comp;
                None
            } else {
                Some((pkt_data, is_comp))
            };

            if let Some((raw_cmd, compressed)) = assembled {
                let plain = if compressed {
                    quicklz::decompress(&raw_cmd)?
                } else {
                    raw_cmd
                };
                let text = String::from_utf8_lossy(&plain).into_owned();
                self.handle_command_text(&text).await?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    pub(super) async fn handle_command_text(&mut self, text: &str) -> AppResult<()> {
        let trimmed = text.trim();
        let (cmd_name, rest) = trimmed.split_once(' ').unwrap_or((trimmed, ""));
        tracing::debug!(cmd_name, len = trimmed.len(), "ts recv command");
        let rows = parse_query_rows(rest);
        let first = rows.first().cloned().unwrap_or_default();

        match cmd_name {
            "initivexpand2" => {
                self.init_done = true;
                self.last_init_datagram = None;
                let license = first.get("l").cloned().unwrap_or_default();
                let omega = first.get("omega").cloned().unwrap_or_default();
                let proof = first.get("proof").cloned().unwrap_or_default();
                let beta = first.get("beta").cloned().unwrap_or_default();

                let (temp_pub, temp_priv) = generate_temporary_key();
                let ek_b64 = base64::engine::general_purpose::STANDARD.encode(temp_pub);
                let beta_bytes = base64::engine::general_purpose::STANDARD
                    .decode(&beta)
                    .unwrap_or_default();
                let mut to_sign = [0u8; 86];
                to_sign[..32].copy_from_slice(&temp_pub);
                let copy_len = beta_bytes.len().min(54);
                to_sign[32..32 + copy_len].copy_from_slice(&beta_bytes[..copy_len]);
                let sig = self.crypt.identity.sign_sha256(&to_sign);
                let sig_b64 = base64::engine::general_purpose::STANDARD.encode(sig);

                let ek_cmd = format!(
                    "clientek ek={} proof={}",
                    escape_ts(&ek_b64),
                    escape_ts(&sig_b64)
                );
                self.send_command(PT_COMMAND, ek_cmd.as_bytes(), true)
                    .await?;

                if let Err(err) = self
                    .crypt
                    .init_crypto_ed25519(&license, &omega, &proof, &beta, &temp_priv)
                {
                    tracing::error!(error = %err, "init_crypto_ed25519 failed");
                    self.fail_handshake(err);
                    return Ok(());
                }
                tracing::debug!(
                    license_len = license.len(),
                    beta_len = beta_bytes.len(),
                    "init_crypto_ed25519 succeeded, sending clientinit"
                );
                self.send_client_init().await?;
            }
            "clientinitiv" => {
                self.init_done = true;
                self.last_init_datagram = None;
                let alpha = first.get("alpha").cloned().unwrap_or_default();
                let beta = first.get("beta").cloned().unwrap_or_default();
                let omega = first.get("omega").cloned().unwrap_or_default();
                if let Err(err) = self.crypt.init_crypto_p256(&alpha, &beta, &omega) {
                    self.fail_handshake(err);
                    return Ok(());
                }
                self.send_client_init().await?;
            }
            "initserver" => {
                let aclid = first
                    .get("aclid")
                    .and_then(|v| v.parse::<u16>().ok())
                    .unwrap_or(0);
                if aclid == 0 {
                    self.fail_handshake(AppError::service_unavailable(
                        "initserver sem aclid válido",
                    ));
                    return Ok(());
                }
                self.client_id = aclid;
                {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    dir.client_id = aclid;
                    dir.server_version = first.get("virtualserver_version").cloned();
                    if let Some(exts) = first
                        .get("virtualserver_extensions")
                        .or_else(|| first.get("extensions"))
                    {
                        dir.server_extensions = exts
                            .split([',', ' ', ';'])
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_ascii_lowercase)
                            .collect();
                    }
                }
                tracing::info!(client_id = aclid, "connected to TeamSpeak server");
                if let Some(tx) = self.connected_tx.take() {
                    let _ = tx.send(Ok(aclid));
                }
            }
            "channellist" => {
                let channels: Vec<TsChannel> = {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for row in rows {
                        if let Some(cid) = row.get("cid") {
                            dir.channels.insert(
                                cid.clone(),
                                TsChannel {
                                    id: cid.clone(),
                                    name: row.get("channel_name").cloned().unwrap_or_default(),
                                    parent_id: row
                                        .get("pid")
                                        .cloned()
                                        .unwrap_or_else(|| "0".to_owned()),
                                },
                            );
                        }
                    }
                    dir.channels.values().cloned().collect()
                };
                if let Some(ref tx) = self.events_tx {
                    let _ = tx.send(TsLiveEvent::DirectoryUpdated(channels));
                }
            }
            "notifycliententerview" => {
                let channels: Vec<TsChannel> = {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for row in rows {
                        if let Some(clid) = row.get("clid").and_then(|v| v.parse::<u64>().ok()) {
                            let cid = row
                                .get("ctid")
                                .or_else(|| row.get("cid"))
                                .cloned()
                                .unwrap_or_else(|| "0".to_owned());
                            if clid == u64::from(dir.client_id) {
                                dir.channel_id = Some(cid.clone());
                                if let Some(uid) = row.get("client_unique_identifier")
                                    && !uid.is_empty()
                                {
                                    dir.own_uid = Some(uid.clone());
                                }
                            }
                            let user = TsUser {
                                id: clid,
                                uid: row
                                    .get("client_unique_identifier")
                                    .cloned()
                                    .unwrap_or_default(),
                                name: row.get("client_nickname").cloned().unwrap_or_default(),
                                channel_id: cid,
                            };
                            let is_new = dir.users.insert(clid, user.clone()).is_none();
                            if is_new
                                && clid != u64::from(dir.client_id)
                                && first.get("reasonid").is_some_and(|reason| reason == "0")
                                && let Some(tx) = &self.events_tx
                            {
                                let _ = tx.send(TsLiveEvent::UserPresence {
                                    kind: "user.joined",
                                    user,
                                });
                            }
                        }
                    }
                    dir.channels.values().cloned().collect()
                };
                if let Some(ref tx) = self.events_tx {
                    let _ = tx.send(TsLiveEvent::DirectoryUpdated(channels));
                }
            }
            "notifyclientleftview" => {
                let channels: Vec<TsChannel> = {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for row in rows {
                        if let Some(clid) = row.get("clid").and_then(|v| v.parse::<u64>().ok())
                            && let Some(user) = dir.users.remove(&clid)
                            && clid != u64::from(dir.client_id)
                            && first.get("reasonid").is_some_and(|reason| {
                                matches!(reason.as_str(), "3" | "5" | "6" | "7" | "8")
                            })
                            && let Some(tx) = &self.events_tx
                        {
                            let _ = tx.send(TsLiveEvent::UserPresence {
                                kind: "user.left",
                                user,
                            });
                        }
                    }
                    dir.channels.values().cloned().collect()
                };
                if let Some(ref tx) = self.events_tx {
                    let _ = tx.send(TsLiveEvent::DirectoryUpdated(channels));
                }
            }
            "notifyclientmoved" => {
                let channels: Vec<TsChannel> = {
                    let mut dir = self
                        .directory
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for row in rows {
                        if let Some(clid) = row.get("clid").and_then(|v| v.parse::<u64>().ok())
                            && let Some(ctid) = row.get("ctid")
                        {
                            if clid == u64::from(dir.client_id) {
                                dir.channel_id = Some(ctid.clone());
                            }
                            let own_client = u64::from(dir.client_id);
                            if let Some(user) = dir.users.get_mut(&clid)
                                && user.channel_id != *ctid
                            {
                                user.channel_id.clone_from(ctid);
                                if clid != own_client
                                    && let Some(tx) = &self.events_tx
                                {
                                    let _ = tx.send(TsLiveEvent::UserPresence {
                                        kind: "user.moved",
                                        user: user.clone(),
                                    });
                                }
                            }
                        }
                    }
                    dir.channels.values().cloned().collect()
                };
                if let Some(ref tx) = self.events_tx {
                    let _ = tx.send(TsLiveEvent::DirectoryUpdated(channels));
                }
            }
            "notifytextmessage" => {
                let invoker_id = first
                    .get("invokerid")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                if invoker_id != 0 && invoker_id != u64::from(self.client_id) {
                    let target_mode = first
                        .get("targetmode")
                        .and_then(|v| v.parse::<u8>().ok())
                        .unwrap_or(2);
                    let sender_uid = first.get("invokeruid").cloned().unwrap_or_default();
                    let invoker_name = first.get("invokername").cloned().unwrap_or_default();
                    let message = first.get("msg").cloned().unwrap_or_default();
                    if let Some(ref tx) = self.events_tx {
                        let _ = tx.send(TsLiveEvent::TextMessage {
                            invoker_id,
                            invoker_uid: sender_uid,
                            invoker_name,
                            message,
                            target_mode,
                        });
                    }
                }
            }
            "notifystreamstarted"
            | "notifystreaminfo"
            | "notifystreamstopped"
            | "notifyjoinstreamrequest"
            | "notifystreamsignaling"
            | "notifystreamclientleft" => {
                if let Some(notif) = parse_stream_notification(trimmed)
                    && let Some(ref tx) = self.events_tx
                {
                    let _ = tx.send(TsLiveEvent::StreamNotification(notif));
                }
            }
            "notifystartupload" => {
                if let Some(tx) = self.pending_ft_upload.take() {
                    let _ = tx.send(Ok(first.clone()));
                }
            }
            "error" => {
                let id = first.get("id").map_or("0", String::as_str);
                if id != "0" {
                    let msg = first.get("msg").cloned().unwrap_or_default();
                    tracing::warn!(error_id = id, msg, "TeamSpeak server error");
                    let err_text = format!("Erro TeamSpeak ({id}): {msg}");
                    if self.connected_tx.is_some() {
                        self.fail_handshake(AppError::service_unavailable(err_text.clone()));
                    }
                    if let Some((_, tx)) = self.pending_response.take() {
                        let _ = tx.send(Err(AppError::service_unavailable(err_text.clone())));
                    }
                    if let Some(tx) = self.pending_ft_upload.take() {
                        let _ = tx.send(Err(AppError::service_unavailable(err_text)));
                    }
                } else if let Some((collected, tx)) = self.pending_response.take() {
                    let _ = tx.send(Ok(collected));
                }
            }
            other => {
                if !other.starts_with("notify")
                    && let Some((ref mut collected, _)) = self.pending_response
                {
                    collected.extend(rows);
                }
            }
        }
        Ok(())
    }

    pub(super) async fn send_client_init(&mut self) -> AppResult<()> {
        let pub_b64 = self.crypt.identity.public_key_base64();
        let hwid =
            base64::engine::general_purpose::STANDARD.encode(Sha1::digest(pub_b64.as_bytes()));
        let cmd = build_client_init_command(
            &self.opts.nickname,
            &self.opts.default_channel,
            &self.opts.default_channel_password,
            &self.opts.server_password,
            self.crypt.identity.offset,
            &hwid,
        );
        self.send_command(PT_COMMAND, cmd.as_bytes(), false).await
    }
}
