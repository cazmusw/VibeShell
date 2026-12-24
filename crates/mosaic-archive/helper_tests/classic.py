"""Synthetic regression for classic archive engine features (direct worker harness)."""
import os
from pathlib import Path
import sys
import tempfile
import zipfile

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'helper'))
import worker


def run(root, target, job):
    frames=[]
    original=worker.emit
    try:
        worker.emit=lambda tag,data: frames.append((tag,data))
        worker.run(job,str(root),str(target))
    finally:
        worker.emit=original
    return frames


def comment_roundtrip():
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp)/'inputs'; root.mkdir()
        (root/'0').write_bytes(b'fixture'*10000)
        out=Path(tmp)/'archive.zip'; out.touch()
        comment='Привет\nclassic ZIP'
        run(root,out,dict(op='create',inputs=1,names=['fixture.txt'],options=dict(format='zip',comment=comment)))
        with zipfile.ZipFile(out) as z:
            assert z.comment==comment.encode()
            assert z.read('fixture.txt')==b'fixture'*10000
        (root/'0').write_bytes(out.read_bytes())
        before=(root/'0').read_bytes()
        frames=run(root,out,dict(op='list',inputs=1))
        assert ('C',comment.encode()) in frames
        run(root,out,dict(op='update',inputs=1,names=[],change=dict(action='set_comment',comment='changed')))
        with zipfile.ZipFile(out) as z:
            assert z.comment==b'changed' and z.testzip() is None
        assert (root/'0').read_bytes()==before

def crc_failure():
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp)/'inputs';root.mkdir();out=Path(tmp)/'unused'
        fixture=root/'0'
        with zipfile.ZipFile(fixture,'w',compression=zipfile.ZIP_STORED) as z:
            z.writestr('file.bin',b'a'*(1<<20))
        data=bytearray(fixture.read_bytes());at=data.index(b'a'*100);data[at+123]^=1;fixture.write_bytes(data)
        try:run(root,out,dict(op='visit',inputs=1))
        except worker.native.Failure as exc:assert exc.code=='zip-crc-failure',exc.code
        else:raise AssertionError('CRC mismatch accepted')

if __name__=='__main__':
    comment_roundtrip()
    crc_failure()
    print('classic comment roundtrip PASS')
