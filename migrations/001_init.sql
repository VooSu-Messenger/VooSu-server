CREATE TABLE users (
    id            SERIAL PRIMARY KEY,
    email         VARCHAR(255),
    username      VARCHAR(255) NOT NULL DEFAULT '',
    name          VARCHAR(255) NOT NULL DEFAULT '',
    surname       VARCHAR(255) NOT NULL DEFAULT '',
    last_seen_at  TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE EXTENSION IF NOT EXISTS pg_trgm;

CREATE UNIQUE INDEX users_email_lower_uidx
    ON users (LOWER(email)) WHERE email IS NOT NULL;
CREATE UNIQUE INDEX users_username_lower_uidx
    ON users (LOWER(username)) WHERE username <> '';
CREATE INDEX users_username_lower_prefix_idx
    ON users (LOWER(username) text_pattern_ops)
    WHERE username <> '';
CREATE INDEX users_name_lower_idx ON users ((LOWER(name)));
CREATE INDEX users_surname_lower_idx ON users ((LOWER(surname)));

CREATE TABLE user_sessions (
    id           SERIAL PRIMARY KEY,
    user_id      INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    access_token VARCHAR(255) NOT NULL,
    expires_at   TIMESTAMPTZ NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX user_sessions_token_uidx ON user_sessions (access_token);
CREATE INDEX user_sessions_user_id_idx ON user_sessions (user_id);

CREATE TABLE device_tokens (
    user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    token      TEXT NOT NULL,
    platform   TEXT NOT NULL DEFAULT '',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, token)
);

CREATE INDEX device_tokens_token_idx ON device_tokens (token);

CREATE TABLE group_chats (
    id           SERIAL PRIMARY KEY,
    creator_id   INTEGER NOT NULL REFERENCES users (id),
    name         VARCHAR(255) NOT NULL DEFAULT '',
    discoverable BOOLEAN NOT NULL DEFAULT FALSE,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX group_chats_discoverable_name_idx
    ON group_chats (discoverable, LOWER(name))
    WHERE discoverable;

CREATE TABLE conversations (
    id         BIGSERIAL PRIMARY KEY,
    kind       SMALLINT NOT NULL,
    user_lo    INTEGER REFERENCES users (id),
    user_hi    INTEGER REFERENCES users (id),
    group_id   INTEGER REFERENCES group_chats (id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT conversations_kind_check CHECK (kind IN (1, 2)),
    CONSTRAINT conversations_shape_check CHECK (
        (kind = 1 AND user_lo IS NOT NULL AND user_hi IS NOT NULL
            AND user_lo < user_hi AND group_id IS NULL)
        OR
        (kind = 2 AND group_id IS NOT NULL
            AND user_lo IS NULL AND user_hi IS NULL)
    )
);

CREATE UNIQUE INDEX conversations_p2p_uidx
    ON conversations (user_lo, user_hi) WHERE kind = 1;
CREATE UNIQUE INDEX conversations_group_uidx
    ON conversations (group_id) WHERE kind = 2;

CREATE TABLE group_members (
    group_id INTEGER NOT NULL REFERENCES group_chats (id) ON DELETE CASCADE,
    user_id  INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role     SMALLINT NOT NULL DEFAULT 0,
    PRIMARY KEY (group_id, user_id)
);

CREATE INDEX group_members_user_id_idx ON group_members (user_id);

CREATE TABLE files (
    id            TEXT PRIMARY KEY,
    owner_user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    mime          TEXT NOT NULL,
    name          TEXT NOT NULL DEFAULT '',
    size          BIGINT NOT NULL,
    sha256        TEXT NOT NULL DEFAULT '',
    storage_path  TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX files_owner_idx ON files (owner_user_id);

CREATE TABLE upload_sessions (
    id            TEXT PRIMARY KEY,
    owner_user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    mime          TEXT NOT NULL,
    name          TEXT NOT NULL DEFAULT '',
    size          BIGINT NOT NULL,
    part_size     INTEGER NOT NULL,
    part_count    INTEGER NOT NULL,
    fingerprint   TEXT NOT NULL DEFAULT '',
    received      BOOLEAN[] NOT NULL,
    staging_dir   TEXT NOT NULL,
    expires_at    TIMESTAMPTZ NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX upload_sessions_owner_fp_idx
    ON upload_sessions (owner_user_id, fingerprint)
    WHERE fingerprint <> '';
CREATE INDEX upload_sessions_expires_idx ON upload_sessions (expires_at);

ALTER TABLE users
    ADD COLUMN photo_file_id TEXT REFERENCES files (id) ON DELETE SET NULL;
ALTER TABLE group_chats
    ADD COLUMN photo_file_id TEXT REFERENCES files (id) ON DELETE SET NULL;

CREATE TABLE messages (
    id              BIGSERIAL PRIMARY KEY,
    conversation_id BIGINT NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    sequence        INTEGER NOT NULL,
    from_user_id    INTEGER NOT NULL REFERENCES users (id),
    text            TEXT NOT NULL DEFAULT '',
    content         JSONB NOT NULL DEFAULT '{}'::jsonb,
    head            JSONB,
    created_at      TIMESTAMPTZ NOT NULL,
    UNIQUE (conversation_id, sequence)
);

CREATE INDEX messages_conversation_seq_idx
    ON messages (conversation_id, sequence);
CREATE INDEX messages_text_trgm_idx
    ON messages USING gin (LOWER(text) gin_trgm_ops);

CREATE TABLE dialogs (
    user_id         INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    conversation_id BIGINT NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    peer_user_id    INTEGER REFERENCES users (id),
    seq             INTEGER NOT NULL DEFAULT 0,
    read_seq        INTEGER NOT NULL DEFAULT 0,
    recv_seq        INTEGER NOT NULL DEFAULT 0,
    muted           BOOLEAN NOT NULL DEFAULT FALSE,
    pinned          BOOLEAN NOT NULL DEFAULT FALSE,
    archived        BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at      TIMESTAMPTZ NOT NULL,
    touched_at      TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (user_id, conversation_id)
);

CREATE INDEX dialogs_user_touched_idx ON dialogs (user_id, touched_at DESC);

CREATE TABLE device_e2e_keys (
    user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    device_id  TEXT NOT NULL,
    pubkey     TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, device_id)
);

CREATE TABLE e2e_key_wraps (
    topic      TEXT NOT NULL,
    epoch      INTEGER NOT NULL DEFAULT 1,
    user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    device_id  TEXT NOT NULL,
    wrap       TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (topic, epoch, user_id, device_id)
);

CREATE INDEX e2e_key_wraps_topic_epoch_idx ON e2e_key_wraps (topic, epoch);
