#!/usr/bin/env python3

"""Connects to the Binance SBE market data streams and forwards events to STDOUT.

Each WebSocket binary message (one SBE event) is written to STDOUT prefixed with its length as a
4-byte little-endian unsigned integer, so that a decoder can split the byte stream back into
individual events. WebSocket text messages (e.g. `serverShutdown` events, or responses to live
subscription requests) are printed to STDERR.

Pings from the server are answered automatically.
"""

import argparse
import os
import struct
import sys

from websocket import (ABNF, WebSocketAddressException, WebSocketBadStatusException,
                       create_connection)

parser = argparse.ArgumentParser(
    description='Receive events from a Binance SBE market data stream')
parser.add_argument('url', help='WebSocket URL to connect to, e.g. '
                    'wss://stream-sbe.binance.com:9443/ws/btcusdt@trade')
parser.add_argument('--api-key', default=os.environ.get('BINANCE_API_KEY'),
                    help='Ed25519 API key sent in the X-MBX-APIKEY header '
                    '(default: $BINANCE_API_KEY)')
parser.add_argument('--count', type=int, default=0,
                    help='Exit after receiving this many events (default: 0, run forever)')
args = parser.parse_args()

if not args.api_key:
    parser.error('an API key is required: pass --api-key or set BINANCE_API_KEY')

try:
    ws = create_connection(args.url, header=[f'X-MBX-APIKEY: {args.api_key}'])
except WebSocketBadStatusException as e:
    sys.exit(f'Connection refused by server: {e}')
except WebSocketAddressException as e:
    sys.exit(f'Could not resolve the host name in {args.url!r} (check the URL, your DNS, '
             f'VPN or proxy settings): {e}')

out = sys.stdout.buffer
received = 0
try:
    while args.count == 0 or received < args.count:
        opcode, data = ws.recv_data()
        if opcode == ABNF.OPCODE_BINARY:
            # Note: This outputs binary data to stdout
            out.write(struct.pack('<I', len(data)))
            out.write(data)
            out.flush()
            received += 1
        elif opcode == ABNF.OPCODE_TEXT:
            print(data.decode('utf-8'), file=sys.stderr, flush=True)
        elif opcode == ABNF.OPCODE_CLOSE:
            break
except KeyboardInterrupt:
    pass
except BrokenPipeError:
    # The decoder exited: silence the error Python would print when flushing STDOUT on exit.
    os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stdout.fileno())
finally:
    ws.close()
