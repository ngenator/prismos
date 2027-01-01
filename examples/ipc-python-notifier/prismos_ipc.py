"""Zero-dependency Python 3 JSON-RPC 2.0 client for the PrismOS Unix-socket IPC API."""

import json
import socket
from typing import Any, Callable, Dict, Optional


class PrismIpcClient:
    def __init__(self, socket_path: str = "/run/prismos/ipc.sock", name: str = "python-client"):
        self.socket_path = socket_path
        self.name = name
        self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._file = None
        self._next_id = 1

    def connect(self) -> Dict[str, Any]:
        self._sock.connect(self.socket_path)
        self._file = self._sock.makefile("r", encoding="utf-8")
        return self.call("sdk.register", {"name": self.name})

    def close(self) -> None:
        if self._file:
            self._file.close()
        self._sock.close()

    def __enter__(self) -> "PrismIpcClient":
        self.connect()
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def call(self, method: str, params: Optional[Dict[str, Any]] = None) -> Dict[str, Any]:
        req_id = self._next_id
        self._next_id += 1
        payload = {
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params or {},
        }
        self._sock.sendall((json.dumps(payload) + "\n").encode("utf-8"))
        while True:
            line = self._file.readline()
            if not line:
                raise ConnectionError("PrismOS IPC socket closed")
            msg = json.loads(line)
            if msg.get("id") == req_id:
                if "error" in msg:
                    raise RuntimeError(f"IPC error: {msg['error']}")
                return msg.get("result", {})

    def publish_card(self, card_id: str, title: str, spec: Dict[str, Any]) -> Dict[str, Any]:
        return self.call("card.publish", {"card_id": card_id, "title": title, "spec": spec})

    def remove_card(self, card_id: str) -> Dict[str, Any]:
        return self.call("card.remove", {"card_id": card_id})

    def notify(self, title: str, body: str) -> Dict[str, Any]:
        return self.call("notify.push", {"title": title, "body": body})

    def chime(self, kind: str = "notify") -> Dict[str, Any]:
        return self.call("audio.chime", {"kind": kind})

    def telemetry(self) -> Dict[str, Any]:
        return self.call("hal.telemetry")

    def listen_events(self, handler: Callable[[str, Dict[str, Any]], None]) -> None:
        self.call("events.subscribe")
        for line in self._file:
            msg = json.loads(line)
            method = msg.get("method", "")
            if method.startswith("event."):
                handler(method[len("event.") :], msg.get("params", {}))
