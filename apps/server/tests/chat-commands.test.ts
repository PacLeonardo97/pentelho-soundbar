import assert from "node:assert/strict";
import { test } from "node:test";

import { commandFromName, helpMessage, parseChatCommand } from "../src/chat-commands.js";

void test("reconhece somente o prefixo configurado e subcomandos separados", () => {
  assert.deepEqual(parseChatCommand("/pentelho help", "/pentelho"), { command: "help", args: [] });
  assert.deepEqual(parseChatCommand("/pentelho play Minha Música", "/pentelho"), {
    command: "play",
    args: ["Minha", "Música"],
  });
  assert.deepEqual(parseChatCommand("/pentelho", "/pentelho"), { command: "help", args: [] });
  assert.equal(parseChatCommand("/pentelhoso help", "/pentelho"), null);
  assert.equal(parseChatCommand("!help", "/pentelho"), null);
});

void test("gera subcomando a partir do nome e lista os personalizados no help", () => {
  assert.equal(commandFromName("Risada Engraçada"), "risada-engracada");

  const help = helpMessage("/pentelho", [{ trigger: "risada", name: "Risada" }]);
  assert.match(help, /\/pentelho help/);
  assert.match(help, /\/pentelho risada — Risada/);
  assert.doesNotMatch(help, /!help/);
});
