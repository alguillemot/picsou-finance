"""What the example connector answers, call by call."""

import os
import unittest
from unittest.mock import patch

from fastapi.testclient import TestClient
from picsou_sidecar.app import KEY_ENV, KEY_HEADER

import main

KEY = "example-connector-test-key"


class ExampleConnectorTest(unittest.TestCase):
    def setUp(self):
        key = patch.dict(os.environ, {KEY_ENV: KEY})
        key.start()
        self.addCleanup(key.stop)
        self.client = TestClient(main.app)
        self.headers = {KEY_HEADER: KEY}

    def test_the_manifest_is_served_to_the_key_holder_as_written(self):
        response = self.client.get("/manifest", headers=self.headers)
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.json(), main.MANIFEST)
        self.assertEqual(response.json()["contractVersion"], 1)


if __name__ == "__main__":
    unittest.main()
