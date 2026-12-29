#!/usr/bin/env python3
"""Answer a kinship propose task from the lab VM using Claude Code.

Listens on 127.0.0.1:8902 only (reachable from the VM as http://10.0.2.2:8902/).

Usage:
  brain.py [model]
"""

import http.server
import subprocess
import sys

MODEL = sys.argv[1] if len(sys.argv) > 1 else "claude-opus-5-6"
HOST = "127.0.0.1"
PORT = 8902


# A hard function takes a model more than ten minutes.
PATIENCE = 1500


class Handler(http.server.BaseHTTPRequestHandler):
    def do_POST(self) -> None:
        length = int(self.headers.get("Content-Length", "0"))
        task = self.rfile.read(length)
        try:
            done = self.ask(task)
        except subprocess.TimeoutExpired:
            self.send_response(504)
            self.end_headers()
            return
        self.send_response(200 if done.returncode == 0 else 502)
        self.end_headers()
        self.wfile.write(done.stdout if done.returncode == 0 else done.stderr)

    def ask(self, task: bytes) -> subprocess.CompletedProcess:
        return subprocess.run(
            [
                "claude",
                "-p",
                "--model",
                MODEL,
                "--tools",
                "",
                "--strict-mcp-config",
                "--no-session-persistence",
                "--output-format",
                "text",
            ],
            input=task,
            capture_output=True,
            timeout=PATIENCE,
            cwd="/tmp",
        )


def main() -> None:
    server = http.server.ThreadingHTTPServer((HOST, PORT), Handler)
    print(f"brain.py listening on http://{HOST}:{PORT}/ (model={MODEL})", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
