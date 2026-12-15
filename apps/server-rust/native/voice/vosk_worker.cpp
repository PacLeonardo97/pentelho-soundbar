// Application IPC adapter for the public Vosk C API. Native faults are confined
// to this persistent subprocess, supervised by the existing Rust supervisor.
#include <vosk_api.h>
#include <json.hpp>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <iostream>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

using Json = nlohmann::json;
constexpr std::size_t MAX_REQUEST_BYTES = 8 * 1024 * 1024;
constexpr std::size_t MAX_PCM_BYTES = 16000 * 30 * 2;

static std::vector<char> decode_pcm(const std::string &encoded) {
    if (encoded.size() > (MAX_PCM_BYTES + 2) / 3 * 4) {
        throw std::runtime_error("Audio exceeds 30 seconds");
    }
    if (encoded.size() % 4 != 0) throw std::runtime_error("Invalid base64 audio size");
    const std::string alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::vector<char> bytes;
    bytes.reserve(encoded.size() / 4 * 3);
    std::uint32_t accumulator = 0;
    int bits = 0;
    bool padding = false;
    unsigned int pad_count = 0;
    for (unsigned char ch : encoded) {
        if (ch == '=') {
            padding = true;
            if (++pad_count > 2) throw std::runtime_error("Invalid base64 padding");
            continue;
        }
        auto index = alphabet.find(ch);
        if (padding || index == std::string::npos) {
            throw std::runtime_error("Invalid base64 audio");
        }
        accumulator = (accumulator << 6) | static_cast<std::uint32_t>(index);
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            bytes.push_back(static_cast<char>((accumulator >> bits) & 255));
        }
    }
    if (bytes.size() > MAX_PCM_BYTES || bytes.size() % 2 != 0) {
        throw std::runtime_error("Invalid PCM audio size");
    }
    return bytes;
}

static bool read_request(std::string &line) {
    line.clear();
    for (char ch; std::cin.get(ch);) {
        if (ch == '\n') return true;
        if (line.size() >= MAX_REQUEST_BYTES) {
            throw std::runtime_error("IPC request exceeds size limit");
        }
        line.push_back(ch);
    }
    return !line.empty();
}

static Json recognize(VoskModel *model, float rate, const Json &request) {
    auto pcm = decode_pcm(request.value("pcm_b64", ""));
    std::string grammar;
    if (request.contains("grammar") && !request["grammar"].is_null()) {
        if (!request["grammar"].is_array() || request["grammar"].size() > 1024) {
            throw std::runtime_error("Invalid recognition grammar");
        }
        const bool has_invalid_phrase = std::any_of(
            request["grammar"].begin(),
            request["grammar"].end(),
            [](const Json &phrase) {
                return !phrase.is_string() || phrase.get_ref<const std::string &>().size() > 1024;
            });
        if (has_invalid_phrase) {
            throw std::runtime_error("Invalid recognition phrase");
        }
        grammar = request["grammar"].dump();
    }
    auto *raw = grammar.empty() ? vosk_recognizer_new(model, rate)
                               : vosk_recognizer_new_grm(model, rate, grammar.c_str());
    std::unique_ptr<VoskRecognizer, decltype(&vosk_recognizer_free)> recognizer(raw, vosk_recognizer_free);
    if (!recognizer) throw std::runtime_error("Vosk recognizer initialization failed");
    vosk_recognizer_set_words(recognizer.get(), 1);
    for (std::size_t offset = 0; offset < pcm.size(); offset += 4000) {
        auto length = static_cast<int>(std::min<std::size_t>(4000, pcm.size() - offset));
        if (vosk_recognizer_accept_waveform(recognizer.get(), pcm.data() + offset, length) < 0) {
            throw std::runtime_error("Vosk inference failed");
        }
    }
    auto result = Json::parse(vosk_recognizer_final_result(recognizer.get()));
    double sum = 0;
    std::size_t count = 0;
    for (const auto &word : result.value("result", Json::array())) {
        if (word.value("word", "") != "[unk]" && word.contains("conf") && word["conf"].is_number()) {
            auto confidence = word["conf"].get<double>();
            if (std::isfinite(confidence)) { sum += std::clamp(confidence, 0.0, 1.0); ++count; }
        }
    }
    return {{"ok", true}, {"text", result.value("text", "")},
            {"confidence", count ? Json(sum / static_cast<double>(count)) : Json(nullptr)}};
}

int main(int argc, char **argv) {
    if (argc == 2 && std::string(argv[1]) == "--version") {
        std::cout << "soundbot-vosk-worker 1\n";
        return 0;
    }
    if (argc != 3) { std::cerr << "Usage: soundbot-vosk-worker MODEL SAMPLE_RATE\n"; return 2; }
    try {
        if (std::string(argv[2]) != "16000") throw std::runtime_error("Sample rate must be 16000 Hz");
        vosk_set_log_level(-1);
        std::unique_ptr<VoskModel, decltype(&vosk_model_free)> model(vosk_model_new(argv[1]), vosk_model_free);
        if (!model) throw std::runtime_error("Vosk model initialization failed");
        std::string line;
        while (read_request(line)) {
            try {
                auto request = Json::parse(line, [](int depth, Json::parse_event_t, Json &) {
                    if (depth > 16) throw std::runtime_error("IPC nesting exceeds limit");
                    return true;
                });
                auto op = request.value("op", "");
                if (op == "ping" || op == "shutdown") {
                    std::cout << Json({{"ok", true}, {"text", ""}, {"confidence", nullptr}}).dump() << std::endl;
                    if (op == "shutdown") break;
                } else if (op == "recognize") {
                    std::cout << recognize(model.get(), 16000, request).dump() << std::endl;
                } else { throw std::runtime_error("Unknown IPC operation"); }
            } catch (const std::exception &) {
                // Do not echo input, transcripts, model paths, or exception payloads.
                std::cout << Json({{"ok", false}, {"error", "Invalid request or native Vosk inference failure"},
                                   {"text", ""}, {"confidence", nullptr}}).dump() << std::endl;
            }
        }
        return 0;
    } catch (const std::exception &) { std::cerr << "Native Vosk worker initialization or framing failed\n"; return 1; }
}
