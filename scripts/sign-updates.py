"""Sign JacaPlan installers and portable builds with OpenSSL 3 on a trusted host."""
import os
from pathlib import Path
import re
import sys
import tempfile

import release_artifacts as artifacts


def sign(folder, version):
    if not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version):
        raise SystemExit("Use the stable workspace version, such as 0.1.0.")
    with tempfile.TemporaryDirectory() as private:
        key = Path(private) / "release.pem"
        key.write_text(os.environ.pop("JACAPLAN_UPDATE_SIGNING_KEY"), encoding="ascii")
        artifacts.check_key(key, artifacts.public_der(os.environ["JACAPLAN_UPDATE_KEY"]))
        payload = Path(private) / "message"
        for name, data in artifacts.messages(folder, artifacts.names(version)):
            signature = artifacts.sign_message(key, payload, data)
            (folder / f"{name}.sig").write_bytes(signature)


if __name__ == "__main__":
    sign(Path(sys.argv[1]), sys.argv[2])
