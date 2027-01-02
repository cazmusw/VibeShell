CREATE INDEX app_executable ON applications(executable);
CREATE TABLE applications(id TEXT PRIMARY KEY, prefix TEXT NOT NULL REFERENCES prefixes(id),
          executable TEXT NOT NULL, signature TEXT NOT NULL, name TEXT NOT NULL, version TEXT DEFAULT '',
          publisher TEXT DEFAULT '', runner TEXT DEFAULT 'auto', runner_version TEXT DEFAULT '',
          cwd TEXT NOT NULL, arguments TEXT NOT NULL DEFAULT '[]', uninstall TEXT DEFAULT '', icon TEXT DEFAULT '',
          size INTEGER, installed INTEGER, last_launch INTEGER, status TEXT NOT NULL DEFAULT 'ready',
          config TEXT NOT NULL DEFAULT '{}', previous TEXT DEFAULT NULL, UNIQUE(prefix, executable));
CREATE TABLE events(seq INTEGER PRIMARY KEY, app TEXT NOT NULL, at INTEGER NOT NULL, event TEXT NOT NULL);
CREATE INDEX match_signature ON applications(signature);
CREATE TABLE owned(id TEXT PRIMARY KEY REFERENCES applications(id), executable TEXT NOT NULL, proof TEXT NOT NULL);
CREATE TABLE prefix_runner(prefix TEXT PRIMARY KEY REFERENCES prefixes(id), runner TEXT NOT NULL);
CREATE TABLE prefixes(id TEXT PRIMARY KEY, path TEXT UNIQUE NOT NULL, legacy INTEGER NOT NULL);
