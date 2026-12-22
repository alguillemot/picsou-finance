"""A reference connector for Picsou's external connector contract.

It talks to no platform: its data is invented. It exists so that the contract is
exercised from both sides, and as the file to copy when writing a real connector.
Picsou calls it with the key it shares with this connector alone
(APP_SIDECAR_API_KEY here, APP_EXTERNAL_CONNECTOR_KEY_<ID> on Picsou's side).
"""

import json
import logging
from pathlib import Path

from picsou_sidecar import create_app

log = logging.getLogger("example-connector")

# What the connector says of itself. Picsou reads it, checks it against the
# contract and builds the sign-in form from it: no code of this connector ever
# runs in Picsou.
MANIFEST = json.loads((Path(__file__).parent / "manifest.json").read_text(encoding="utf-8"))

app = create_app(request_log=(log, "example"), title="Example connector", docs_url=None, redoc_url=None)


@app.get("/manifest")
async def manifest() -> dict:
    return MANIFEST
