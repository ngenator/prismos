#!/usr/bin/env python3
"""Example Python notifier that connects to PrismOS via Unix socket and pushes a live card."""

import argparse
from prismos_ipc import PrismIpcClient


def main() -> None:
    parser = argparse.ArgumentParser(description="PrismOS Python IPC notifier demo")
    parser.add_argument("--socket", default="/run/prismos/ipc.sock", help="Path to PrismOS IPC socket")
    parser.add_argument("--title", default="Python Alert", help="Notification title")
    parser.add_argument("--body", default="Hello from zero-dep Python IPC!", help="Notification body")
    parser.add_argument("--listen", action="store_true", help="Keep listening for Glass gestures")
    args = parser.parse_args()

    with PrismIpcClient(args.socket, name="python-notifier") as client:
        tel = client.telemetry()
        bat = tel.get("telemetry", {}).get("battery_pct", "?")
        card_res = client.publish_card(
            "status",
            args.title,
            {
                "kind": "card",
                "title": args.title,
                "subtitle": f"PYTHON IPC  •  BATTERY {bat}%",
                "body": args.body,
                "footer": "Published over Unix socket JSON-RPC",
                "accent": "cyan",
                "icon": "code",
            },
        )
        client.chime("notify")
        print(f"Published card: {card_res}")

        if args.listen:
            print("Listening for Glass events (Ctrl-C to exit)...")
            client.listen_events(lambda ev, data: print(f"event {ev}: {data}"))


if __name__ == "__main__":
    main()
