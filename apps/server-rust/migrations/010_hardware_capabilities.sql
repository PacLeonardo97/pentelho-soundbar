CREATE TABLE hardware_capabilities (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 category TEXT NOT NULL,
 capability_key TEXT NOT NULL UNIQUE,
 value_json TEXT NOT NULL CHECK(json_valid(value_json)),
 status TEXT NOT NULL CHECK(status IN ('available','unavailable','unsupported','unknown','error')),
 source TEXT NOT NULL,
 metadata_json TEXT CHECK(metadata_json IS NULL OR json_valid(metadata_json)),
 detected_at TEXT NOT NULL,
 updated_at TEXT NOT NULL,
 schema_version INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX idx_hardware_capabilities_category ON hardware_capabilities(category);
CREATE INDEX idx_hardware_capabilities_status ON hardware_capabilities(status);
