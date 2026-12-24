"""Read the actual private session index's last coherent allocated total.

The platform fixtures only call this for their own synthetic folder. Connecting
with mode=ro never creates or modifies the index; SQLite WAL readers see a
consistent committed result while the independent writer continues indexing.
"""

from contextlib import closing
import os
from pathlib import Path
import sqlite3


def last_totals(cache_home, path):
    database = Path(cache_home) / "mosaic-folder-index/index.db"
    if not database.is_file():
        return None
    try:
        with closing(sqlite3.connect(database.resolve().as_uri() + "?mode=ro", uri=True, timeout=0.1)) as db:
            row = db.execute(
                "SELECT dirs.last_l, dirs.last_a FROM roots JOIN dirs ON roots.dir=dirs.id "
                "WHERE roots.path=? AND roots.policy=0 AND dirs.attached=1",
                (os.fsencode(path),),
            ).fetchone()
            return row if row and row[0] is not None and row[1] is not None else None
    except sqlite3.OperationalError:
        # The schema/first WAL transaction may still be opening; callers poll
        # for the precise expected disk-allocation total with a strict timeout.
        return None


def last_allocated(cache_home, path):
    totals=last_totals(cache_home,path)
    return totals[1] if totals is not None else None
