CREATE TABLE IF NOT EXISTS books(
    id TEXT PRIMARY KEY,
    library TEXT NOT NULL,
    rel TEXT NOT NULL,
    legacy_id TEXT NOT NULL,
    folder TEXT NOT NULL,
    sort_name TEXT NOT NULL,
    name TEXT NOT NULL,
    name_search TEXT NOT NULL,
    folder_search TEXT NOT NULL,
    ext TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    author TEXT NOT NULL DEFAULT '',
    publisher TEXT NOT NULL DEFAULT '',
    publish_date TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL DEFAULT '',
    keyword TEXT NOT NULL DEFAULT '',
    tag_search TEXT NOT NULL DEFAULT '',
    page_count INTEGER NOT NULL DEFAULT 0,
    download_count INTEGER NOT NULL DEFAULT 0,
    tele_file_id TEXT NOT NULL DEFAULT '',
    channel_id TEXT NOT NULL DEFAULT '',
    message_id INTEGER NOT NULL DEFAULT 0,
    cover TEXT NOT NULL DEFAULT '',
    processed INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    UNIQUE(library, rel)
);
CREATE INDEX IF NOT EXISTS books_by_name ON books(deleted, sort_name, id);
CREATE INDEX IF NOT EXISTS books_by_date ON books(deleted, mtime, id);
CREATE INDEX IF NOT EXISTS books_by_library ON books(deleted, library, sort_name, id);
CREATE INDEX IF NOT EXISTS books_by_folder ON books(deleted, folder, sort_name, id);
CREATE INDEX IF NOT EXISTS books_by_downloads ON books(deleted, download_count DESC, mtime DESC, id);
CREATE INDEX IF NOT EXISTS books_by_legacy ON books(legacy_id, deleted);

CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, number INTEGER NOT NULL);
INSERT OR IGNORE INTO settings VALUES('revision', 0);

CREATE VIRTUAL TABLE IF NOT EXISTS books_fts USING fts5(
    name_search, folder_search, tag_search, tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS books_index_insert AFTER INSERT ON books WHEN new.deleted=0 BEGIN
    INSERT INTO books_fts(rowid,name_search,folder_search,tag_search)
    VALUES(new.rowid,new.name_search,new.folder_search,new.tag_search);
END;
CREATE TRIGGER IF NOT EXISTS books_index_delete AFTER DELETE ON books BEGIN
    DELETE FROM books_fts WHERE rowid=old.rowid;
END;
CREATE TRIGGER IF NOT EXISTS books_index_update
AFTER UPDATE OF name_search, folder_search, tag_search, deleted ON books
WHEN old.name_search <> new.name_search OR old.folder_search <> new.folder_search
    OR old.tag_search <> new.tag_search OR old.deleted <> new.deleted
BEGIN
    DELETE FROM books_fts WHERE rowid=old.rowid;
    INSERT INTO books_fts(rowid,name_search,folder_search,tag_search)
    SELECT new.rowid,new.name_search,new.folder_search,new.tag_search WHERE new.deleted=0;
END;
