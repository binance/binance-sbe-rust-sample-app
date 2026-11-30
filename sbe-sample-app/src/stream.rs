//! Decodes Binance Spot SBE market data stream events (schema `stream_1_0.xml`, schema ID 1).
//! Used by `sbe-sample-app --stream`.
//!
//! Input (STDIN): a sequence of frames, each one being a WebSocket binary message prefixed with
//! its length as a 4-byte little-endian unsigned integer. This is the format produced by
//! `tools/websocket_stream.py`.
//!
//! Output (STDOUT): one JSON object per decoded event (JSON Lines).

use self::events::{Decimal, PriceLevel, StreamEvent, Trade};
use anyhow::{anyhow, bail};
use spot_stream::{
    best_bid_ask_stream_event_codec, best_bid_ask_stream_event_codec::BestBidAskStreamEventDecoder,
    bool_enum::BoolEnum, depth_diff_stream_event_codec,
    depth_diff_stream_event_codec::DepthDiffStreamEventDecoder, depth_snapshot_stream_event_codec,
    depth_snapshot_stream_event_codec::DepthSnapshotStreamEventDecoder,
    message_header_codec::MessageHeaderDecoder, message_header_codec::ENCODED_LENGTH,
    trades_stream_event_codec, trades_stream_event_codec::TradesStreamEventDecoder, ReadBuf,
    SBE_SCHEMA_ID, SBE_SCHEMA_VERSION,
};
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::panic;

mod events;

fn into_bool(value: BoolEnum) -> anyhow::Result<bool> {
    Ok(match value {
        BoolEnum::True => true,
        BoolEnum::False => false,
        BoolEnum::NullVal => bail!("Bool value unexpectedly set to NullVal"),
    })
}

/// Reads the `bids` or `asks` repeating group of a depth event and returns the decoded levels
/// together with the parent decoder (which is needed to keep reading the message).
macro_rules! decode_levels {
    ($group:expr, $price_exponent:expr, $qty_exponent:expr) => {{
        let mut group = $group;
        let count = usize::from(group.count());
        let mut levels = Vec::with_capacity(count);
        for _ in 0..count {
            group.advance()?;
            levels.push(PriceLevel(
                Decimal::new(group.price(), $price_exponent),
                Decimal::new(group.qty(), $qty_exponent),
            ));
        }
        (levels, group.parent()?)
    }};
}

/// Reads the trailing `symbol` variable-length field.
macro_rules! decode_symbol {
    ($decoder:expr) => {{
        let coordinates = $decoder.symbol_decoder();
        let slice = $decoder.symbol_slice(coordinates);
        String::from_utf8(slice.into())?
    }};
}

fn decode_trades(header: MessageHeaderDecoder<ReadBuf<'_>>) -> anyhow::Result<StreamEvent> {
    let decoder = TradesStreamEventDecoder::default().header(header, 0);
    let event_time = decoder.event_time();
    let transact_time = decoder.transact_time();
    let price_exponent = decoder.price_exponent();
    let qty_exponent = decoder.qty_exponent();

    let mut trades_decoder = decoder.trades_decoder();
    let count = trades_decoder.count().try_into()?;
    let mut trades = Vec::with_capacity(count);
    for _ in 0..count {
        trades_decoder.advance()?;
        trades.push(Trade {
            id: trades_decoder.id(),
            price: Decimal::new(trades_decoder.price(), price_exponent),
            qty: Decimal::new(trades_decoder.qty(), qty_exponent),
            is_buyer_maker: into_bool(trades_decoder.is_buyer_maker())?,
            is_best_match: into_bool(trades_decoder.is_best_match())?,
        });
    }
    let mut decoder = trades_decoder.parent()?;

    Ok(StreamEvent::TradesStreamEvent {
        event_time,
        transact_time,
        symbol: decode_symbol!(decoder),
        trades,
    })
}

fn decode_best_bid_ask(header: MessageHeaderDecoder<ReadBuf<'_>>) -> anyhow::Result<StreamEvent> {
    let mut decoder = BestBidAskStreamEventDecoder::default().header(header, 0);
    let price_exponent = decoder.price_exponent();
    let qty_exponent = decoder.qty_exponent();
    Ok(StreamEvent::BestBidAskStreamEvent {
        event_time: decoder.event_time(),
        book_update_id: decoder.book_update_id(),
        bid_price: Decimal::new(decoder.bid_price(), price_exponent),
        bid_qty: Decimal::new(decoder.bid_qty(), qty_exponent),
        ask_price: Decimal::new(decoder.ask_price(), price_exponent),
        ask_qty: Decimal::new(decoder.ask_qty(), qty_exponent),
        symbol: decode_symbol!(decoder),
    })
}

fn decode_depth_snapshot(header: MessageHeaderDecoder<ReadBuf<'_>>) -> anyhow::Result<StreamEvent> {
    let decoder = DepthSnapshotStreamEventDecoder::default().header(header, 0);
    let event_time = decoder.event_time();
    let book_update_id = decoder.book_update_id();
    let price_exponent = decoder.price_exponent();
    let qty_exponent = decoder.qty_exponent();

    let (bids, decoder) = decode_levels!(decoder.bids_decoder(), price_exponent, qty_exponent);
    let (asks, mut decoder) = decode_levels!(decoder.asks_decoder(), price_exponent, qty_exponent);

    Ok(StreamEvent::DepthSnapshotStreamEvent {
        event_time,
        book_update_id,
        symbol: decode_symbol!(decoder),
        bids,
        asks,
    })
}

fn decode_depth_diff(header: MessageHeaderDecoder<ReadBuf<'_>>) -> anyhow::Result<StreamEvent> {
    let decoder = DepthDiffStreamEventDecoder::default().header(header, 0);
    let event_time = decoder.event_time();
    let first_book_update_id = decoder.first_book_update_id();
    let last_book_update_id = decoder.last_book_update_id();
    let price_exponent = decoder.price_exponent();
    let qty_exponent = decoder.qty_exponent();

    let (bids, decoder) = decode_levels!(decoder.bids_decoder(), price_exponent, qty_exponent);
    let (asks, mut decoder) = decode_levels!(decoder.asks_decoder(), price_exponent, qty_exponent);

    Ok(StreamEvent::DepthDiffStreamEvent {
        event_time,
        first_book_update_id,
        last_book_update_id,
        symbol: decode_symbol!(decoder),
        bids,
        asks,
    })
}

fn decode_event(payload: &[u8]) -> anyhow::Result<StreamEvent> {
    if payload.len() < ENCODED_LENGTH {
        bail!(
            "Frame too short ({} bytes) for an SBE message header",
            payload.len()
        );
    }
    let header = MessageHeaderDecoder::default().wrap(ReadBuf::new(payload), 0);

    let schema_id = header.schema_id();
    if schema_id != SBE_SCHEMA_ID {
        bail!("Unexpected schema ID. Got {schema_id}; expected {SBE_SCHEMA_ID}");
    }
    let version = header.version();
    if version != SBE_SCHEMA_VERSION {
        eprintln!(
            "Warning: Unexpected schema version. Got {version}; expected {SBE_SCHEMA_VERSION}"
        );
    }

    match header.template_id() {
        trades_stream_event_codec::SBE_TEMPLATE_ID => decode_trades(header),
        best_bid_ask_stream_event_codec::SBE_TEMPLATE_ID => decode_best_bid_ask(header),
        depth_snapshot_stream_event_codec::SBE_TEMPLATE_ID => decode_depth_snapshot(header),
        depth_diff_stream_event_codec::SBE_TEMPLATE_ID => decode_depth_diff(header),
        template_id => bail!("Unexpected template ID {template_id}"),
    }
}

/// Fills `buf` as much as possible, returning the number of bytes read (less than `buf.len()`
/// only on EOF).
fn read_full(input: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match input.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Reads the next length-prefixed frame into `frame`. Returns `false` on a clean EOF.
fn read_frame(input: &mut impl Read, frame: &mut Vec<u8>) -> anyhow::Result<bool> {
    let mut length_prefix = [0u8; 4];
    match read_full(input, &mut length_prefix)? {
        0 => return Ok(false),
        4 => {}
        _ => bail!("Unexpected EOF: truncated frame length"),
    }
    let length = u32::from_le_bytes(length_prefix).try_into()?;
    frame.resize(length, 0);
    input
        .read_exact(frame)
        .map_err(|e| anyhow!("Unexpected EOF: missing frame payload ({e})"))?;
    Ok(true)
}

/// Decodes length-prefixed stream events from STDIN until EOF.
pub fn run() -> anyhow::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = BufWriter::new(io::stdout().lock());
    let mut frame = Vec::with_capacity(64 * 1024);
    let mut failures = 0usize;

    while read_frame(&mut input, &mut frame)? {
        match panic::catch_unwind(|| decode_event(&frame)) {
            Ok(Ok(event)) => {
                serde_json::to_writer(&mut output, &event)?;
                writeln!(output)?;
                output.flush()?;
            }
            Ok(Err(e)) => {
                eprintln!("Failed to decode frame: {e}");
                failures += 1;
            }
            Err(_) => {
                eprintln!("Failed to decode frame: malformed SBE message");
                failures += 1;
            }
        }
    }

    if failures > 0 {
        bail!("{failures} frame(s) could not be decoded");
    }
    Ok(())
}
