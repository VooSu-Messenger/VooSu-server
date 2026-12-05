CREATE TABLE IF NOT EXISTS users (
    id TEXT PRIMARY KEY,
    email TEXT UNIQUE,
    username TEXT UNIQUE,
    first_name TEXT NOT NULL DEFAULT '',
    last_name TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS users_first_name_lower_idx
    ON users ((lower(first_name)));

CREATE INDEX IF NOT EXISTS users_last_name_lower_idx
    ON users ((lower(last_name)));

CREATE TABLE IF NOT EXISTS chats (
    id TEXT PRIMARY KEY,
    seq INT NOT NULL DEFAULT 0,
    title TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS chats_title_lower_idx
    ON chats ((lower(title)));

CREATE TABLE IF NOT EXISTS chat_subscribers (
    chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (chat_id, user_id)
);

CREATE TABLE IF NOT EXISTS messages (
    chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
    seq INT NOT NULL,
    from_user TEXT NOT NULL,
    ts TIMESTAMPTZ NOT NULL,
    text TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (chat_id, seq)
);

CREATE INDEX IF NOT EXISTS messages_chat_seq_idx ON messages(chat_id, seq);

CREATE TABLE IF NOT EXISTS contacts (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    chat_id TEXT NOT NULL,
    peer_user TEXT NOT NULL DEFAULT '',
    acs_mode TEXT NOT NULL DEFAULT 'N',
    title TEXT NOT NULL DEFAULT '',
    seq INT NOT NULL DEFAULT 0,
    read_seq INT NOT NULL DEFAULT 0,
    recv_seq INT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL,
    touched_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (user_id, chat_id)
);
