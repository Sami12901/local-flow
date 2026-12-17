CREATE TABLE IF NOT EXISTS kb_chunks (
    id TEXT PRIMARY KEY,
    source_type TEXT NOT NULL,
    source_id TEXT NOT NULL,
    source_title TEXT NOT NULL DEFAULT '',
    chunk_index INTEGER NOT NULL,
    chunk_text TEXT NOT NULL,
    embedding BLOB,
    created_at TEXT NOT NULL,
    is_deleted INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_kb_source ON kb_chunks(source_type, source_id);
CREATE INDEX IF NOT EXISTS idx_kb_active ON kb_chunks(is_deleted, created_at DESC);

CREATE VIRTUAL TABLE IF NOT EXISTS kb_fts USING fts5(
    chunk_text,
    content='kb_chunks',
    content_rowid='rowid',
    tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS kb_chunks_ai AFTER INSERT ON kb_chunks BEGIN
    INSERT INTO kb_fts(rowid, chunk_text) VALUES (new.rowid, new.chunk_text);
END;

CREATE TRIGGER IF NOT EXISTS kb_chunks_ad AFTER DELETE ON kb_chunks BEGIN
    INSERT INTO kb_fts(kb_fts, rowid, chunk_text) VALUES ('delete', old.rowid, old.chunk_text);
END;

CREATE TRIGGER IF NOT EXISTS kb_chunks_au AFTER UPDATE ON kb_chunks BEGIN
    INSERT INTO kb_fts(kb_fts, rowid, chunk_text) VALUES ('delete', old.rowid, old.chunk_text);
    INSERT INTO kb_fts(rowid, chunk_text) VALUES (new.rowid, new.chunk_text);
END;
