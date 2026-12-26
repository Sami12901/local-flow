-- v0.4.0 Wispr + Bangla migration
-- Note: Column additions (ALTER TABLE ... ADD COLUMN) for existing tables
-- (`history`, `dictionary`, `meetings`, `notetaker_chat_messages`, `kb_chunks`, `todos`)
-- are applied idempotently via Rust `ensure_column` before this script executes.

CREATE TABLE IF NOT EXISTS dictionary_suggestions (
    id TEXT PRIMARY KEY,
    phrase TEXT NOT NULL,
    suggested_replacement TEXT NOT NULL,
    occurrences INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL DEFAULT 'pending',
    source_history_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_dict_suggestions_phrase
    ON dictionary_suggestions(lower(phrase), lower(suggested_replacement));
CREATE INDEX IF NOT EXISTS idx_dict_suggestions_status
    ON dictionary_suggestions(status, occurrences DESC);

CREATE TABLE IF NOT EXISTS contacts (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    email TEXT,
    role TEXT,
    company TEXT,
    notes TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    modified_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_contacts_name ON contacts(lower(name));

CREATE TABLE IF NOT EXISTS meeting_mentions (
    id TEXT PRIMARY KEY,
    meeting_id TEXT NOT NULL,
    contact_id TEXT NOT NULL,
    context_snippet TEXT,
    created_at TEXT NOT NULL,
    FOREIGN KEY(meeting_id) REFERENCES meetings(id) ON DELETE CASCADE,
    FOREIGN KEY(contact_id) REFERENCES contacts(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_meeting_mentions_meeting ON meeting_mentions(meeting_id);
CREATE INDEX IF NOT EXISTS idx_meeting_mentions_contact ON meeting_mentions(contact_id);

CREATE TABLE IF NOT EXISTS ask_skills (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    prompt_template TEXT NOT NULL,
    output_language TEXT,
    is_builtin INTEGER NOT NULL DEFAULT 0,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    modified_at TEXT NOT NULL
);

-- Missing performance indexes
CREATE INDEX IF NOT EXISTS idx_meetings_folder ON meetings(folder_id);
CREATE INDEX IF NOT EXISTS idx_meetings_created ON meetings(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_note_versions_note_ts ON note_versions(note_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_todos_status_due ON todos(status, due_at);
CREATE INDEX IF NOT EXISTS idx_todos_remind ON todos(status, remind_at, fired_at);
CREATE INDEX IF NOT EXISTS idx_todos_meeting ON todos(meeting_id);
CREATE INDEX IF NOT EXISTS idx_history_flagged ON history(is_flagged, timestamp DESC);

-- Upgrade KB FTS5 index to cover both source_title and chunk_text
DROP TRIGGER IF EXISTS kb_chunks_ai;
DROP TRIGGER IF EXISTS kb_chunks_ad;
DROP TRIGGER IF EXISTS kb_chunks_au;
DROP TABLE IF EXISTS kb_fts;

CREATE VIRTUAL TABLE kb_fts USING fts5(
    source_title,
    chunk_text,
    content='kb_chunks',
    content_rowid='rowid',
    tokenize='unicode61'
);

CREATE TRIGGER kb_chunks_ai AFTER INSERT ON kb_chunks BEGIN
    INSERT INTO kb_fts(rowid, source_title, chunk_text)
    VALUES (new.rowid, new.source_title, new.chunk_text);
END;

CREATE TRIGGER kb_chunks_ad AFTER DELETE ON kb_chunks BEGIN
    INSERT INTO kb_fts(kb_fts, rowid, source_title, chunk_text)
    VALUES ('delete', old.rowid, old.source_title, old.chunk_text);
END;

CREATE TRIGGER kb_chunks_au AFTER UPDATE ON kb_chunks BEGIN
    INSERT INTO kb_fts(kb_fts, rowid, source_title, chunk_text)
    VALUES ('delete', old.rowid, old.source_title, old.chunk_text);
    INSERT INTO kb_fts(rowid, source_title, chunk_text)
    VALUES (new.rowid, new.source_title, new.chunk_text);
END;

INSERT INTO kb_fts(kb_fts) VALUES ('rebuild');

-- Seed 5 built-in Ask Anything skills
INSERT OR IGNORE INTO ask_skills (
    id, name, description, prompt_template, output_language, is_builtin, sort_order, created_at, modified_at
) VALUES
    (
        'executive_brief',
        'Executive Brief',
        'Concise leadership briefing highlighting goals, key risks, decisions, and next steps.',
        'Summarize the context as an executive brief with sections: Objective, Key Takeaways, Decisions, Risks/Blockers, and Next Steps. Stay strictly grounded in the provided excerpts.',
        'en',
        1,
        0,
        '2026-01-01T00:00:00.000Z',
        '2026-01-01T00:00:00.000Z'
    ),
    (
        'follow_up_email',
        'Follow-Up Email',
        'Draft a polite, ready-to-send recap email with owners and deadlines.',
        'Write a crisp follow-up email summarizing what was discussed, settled decisions, and concrete action items with owners/dates if mentioned. Include a clear Subject line.',
        'en',
        1,
        1,
        '2026-01-01T00:00:00.000Z',
        '2026-01-01T00:00:00.000Z'
    ),
    (
        'bn_meeting_summary',
        'বাংলা মিটিং সামারি',
        'সহজ ও প্রাঞ্জল বাংলায় মিটিংয়ের সিদ্ধান্ত, আলোচনা ও পরবর্তী করণীয়ের সারসংক্ষেপ।',
        'প্রদত্ত তথ্য থেকে প্রমিত বাংলায় একটি গোছানো সারসংক্ষেপ লিখুন: ১) মূল আলোচনা, ২) চূড়ান্ত সিদ্ধান্ত, ৩) পরবর্তী করণীয় (দায়িত্বপ্রাপ্ত ব্যক্তি ও সময়সহ, যদি উল্লেখ থাকে)। ইংরেজি কারিগরি শব্দ অপরিবর্তিত রাখুন।',
        'bn',
        1,
        2,
        '2026-01-01T00:00:00.000Z',
        '2026-01-01T00:00:00.000Z'
    ),
    (
        'decision_log',
        'Decision Log',
        'Extract only confirmed decisions, rationale, and deferred questions.',
        'List ONLY settled decisions confirmed in the source material, each with Decision, Rationale, and Owner (if stated). Separate any unresolved or deferred questions at the end.',
        'en',
        1,
        3,
        '2026-01-01T00:00:00.000Z',
        '2026-01-01T00:00:00.000Z'
    ),
    (
        'dev_ticket_spec',
        'Dev Ticket Spec',
        'Convert discussion notes into an engineering ticket with acceptance criteria.',
        'Turn the context into a structured engineering ticket containing: Title, Problem Statement, Scope / Requirements, Acceptance Criteria (checklist), and Open Questions.',
        'en',
        1,
        4,
        '2026-01-01T00:00:00.000Z',
        '2026-01-01T00:00:00.000Z'
    );
