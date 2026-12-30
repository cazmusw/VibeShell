"""Compiled search syntax. Filter parameters are data, never SQL or shell code."""
import datetime
import fnmatch
import os
import re
import shlex
import stat
import time
import unicodedata


def fold(text):
    return unicodedata.normalize("NFC", unicodedata.normalize("NFC", text).casefold())

def display(path):
    return os.fsdecode(path).encode("utf-8", "replace").decode()

IMAGE = frozenset("png jpg jpeg gif webp avif svg bmp heic tiff tif ico".split())
VIDEO = frozenset("mp4 mkv webm mov avi mpeg mpg m4v".split())
def kind_of(mode, ext):
    if stat.S_ISDIR(mode): return "folder"
    if stat.S_ISLNK(mode): return "link"
    if not stat.S_ISREG(mode): return "other"
    return "image" if ext in IMAGE else "video" if ext in VIDEO else "file"

class Query:
    def __init__(self, text):
        self.names, self.filters, self.reads = [], [], []
        self.ext = None
        if len(text) > 4096:
            raise ValueError("query too long")
        for token in shlex.split(fold(text)):
            key, sep, value = token.partition(":")
            if not sep or key not in {"ext", "type", "size", "modified", "path","content","archive"}:
                self.names.append(token)
            elif not value:
                raise ValueError(key)
            elif key in ("content","archive"):
                self.reads.append((key,value))
            elif key == "ext":
                self.ext = value.lstrip(".")
                self.filters.append(("ext", self.ext))
            elif key == "type":
                if value not in {"file", "folder", "image", "video", "link", "other"}:
                    raise ValueError(key)
                self.filters.append((key,value))
            elif key == "path":
                self.filters.append((key,value))
            elif key == "size":
                parsed = re.fullmatch(r"([<>])(\d+(?:\.\d+)?)(b|kb|mb|gb|tb|kib|mib|gib|tib)?", value)
                if not parsed:
                    raise ValueError(key)
                unit = parsed[3] or "b"
                base = 1024 if "i" in unit else 1000
                power = "bkmgt".index(unit[0])
                if len(parsed[2])>20:raise ValueError(key)
                self.filters.append((parsed[1], int(float(parsed[2]) * base**power)))
            else:
                if value == "today":
                    start = datetime.datetime.combine(datetime.date.today(), datetime.time()).timestamp()
                elif (days := re.fullmatch(r"(\d{1,5})d", value)):
                    start = time.time() - int(days[1])*86400
                else:
                    raise ValueError(key)
                self.filters.append((key, int(start * 1_000_000_000)))
    def score(self, name, full, ext, mode, size, mtime):
        kind = kind_of(mode, ext)
        for key, val in self.filters:
            if key == "ext" and ext != val: return None
            if key == "type" and not (kind == val or val == "file" and stat.S_ISREG(mode)): return None
            if key == "path" and val not in full: return None
            if key == ">" and size <= val: return None
            if key == "<" and size >= val: return None
            if key == "modified" and mtime < val: return None
        rank = 0 if self.names else 4
        for word in self.names:
            if name == word: r = 0
            elif any(c in word for c in "*?["):
                if not fnmatch.fnmatchcase(name,word): return None
                r = 1 if word.endswith("*") and not word.startswith("*") else 2
            elif name.startswith(word): r = 1
            elif word in name: r = 2
            elif word in full: r = 3
            else: return None
            rank = max(rank,r)
        return rank
