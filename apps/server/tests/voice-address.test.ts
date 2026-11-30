import assert from "node:assert/strict";
import { test } from "node:test";

import { resolveVoiceAddress } from "../src/voice-address.js";

void test("seleciona UDP4 para IPv4 literal", async () => {
  assert.equal(await resolveVoiceAddress("127.0.0.1", 9987), "127.0.0.1:9987");
});

void test("formata IPv6 literal para a biblioteca escolher UDP6", async () => {
  assert.equal(await resolveVoiceAddress("2001:db8::1", 9987), "[2001:db8::1]:9987");
});

void test("rejeita porta e host inválidos", async () => {
  await assert.rejects(resolveVoiceAddress("example.com", 0), /TS_PORT/);
  await assert.rejects(resolveVoiceAddress("https://example.com", 9987), /TS_HOST/);
});
