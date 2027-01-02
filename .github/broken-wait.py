# A session that never says the wait ended the transfer, run in apple/.
from pathlib import Path
p = Path("Packages/TableProCore/Sources/TableProHTTP/HeldBackSession.swift"); s = p.read_text()
old = "let (longest, recent, sinceRelease) = lock.withLock {"
assert s.count(old) == 1
p.write_text(s.replace(old, "if waitingByteLimit > 0 { return error }\n        " + old))
