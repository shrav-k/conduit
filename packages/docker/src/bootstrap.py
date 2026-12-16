# Executed by the pinned image's isolated interpreter. Read exactly one frame on fd 0.
import json
import os
import sys

def take(count):
    data = bytearray()
    while len(data) < count:
        part = os.read(0, count - len(data))
        if not part:
            raise EOFError
        data.extend(part)
    return data

def launch():
    size = int.from_bytes(take(4), 'big')
    if not 0 < size <= 262144:
        raise ValueError
    raw = take(size)
    if not raw.lstrip().startswith(b"{"):
        raise ValueError
    entries = json.loads(raw.decode("utf8"), object_pairs_hook=lambda pairs: pairs)
    raw[:] = bytes(size)
    names = {"ca.crt", "jwks.json", "controller-id", "token"}
    if len(entries) != len(names) or {name for name, _ in entries} != names:
        raise ValueError
    os.umask(0o077)
    directory = os.environ["CONDUIT_IDENTITY_DIR"]
    os.mkdir(directory, 0o700)
    created = []
    try:
        for name, value in entries:
            if not isinstance(value, str) or not value:
                raise ValueError
            path = os.path.join(directory, name)
            with open(path, "xb") as stream:
                created.append(path)
                stream.write(value.encode("utf8"))
        os.mkdir(os.environ["CONDUIT_HOME"], 0o700)
        os.write(1, b"OK")
        for key in list(os.environ):
            if key.upper().startswith("CONDUIT_") and key not in (
                    "CONDUIT_HOME", "CONDUIT_IDENTITY_DIR", "CONDUIT_ISOLATION"):
                del os.environ[key]
        os.execvp(sys.argv[1], sys.argv[1:])
    except BaseException:
        for path in created:
            os.unlink(path)
        os.rmdir(directory)
        raise

try:
    launch()
except BaseException:
    os._exit(1)
