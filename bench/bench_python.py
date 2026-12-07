"""Local pipeline micro-benchmark for the Python original.

Run it from the original Python checkout with its virtualenv, so that
`olx_hunter` is importable:

    .venv\\Scripts\\python.exe bench_python.py

The workload matches `examples/bench.rs`: 20,000 synthetic listings through
validation, local filters, contact redaction, payload building and the SHA-256
cache key. Network time is not included.
"""

import json
import time
from datetime import datetime, timedelta, timezone

from olx_hunter.analysis import cache_key, payload_for
from olx_hunter.config import Config
from olx_hunter.listings import Listing, filter_reason

ITEMS = 20_000

config = Config(
    query="ThinkPad T14",
    city="Алматы",
    max_price_kzt=200000,
    reference_price_kzt=230000,
)
now = datetime.now(timezone.utc)
items = [
    {
        "url": f"https://www.olx.kz/d/obyavlenie/thinkpad-t14-ID{index}.html",
        "title": f"Lenovo ThinkPad T14 16GB SSD 512 #{index}",
        "price_kzt": 150000 + (index % 50) * 1000,
        "city": "Алматы",
        "published_at": (now - timedelta(hours=index % 10)).isoformat(),
        "description": "Рабочий ноутбук, звоните +7 777 123 45 67, почта seller@example.com " * 3,
        "attributes": {"ram_gb": 16, "ssd_gb": 512, "state": "used"},
    }
    for index in range(ITEMS)
]


def process() -> int:
    kept = 0
    for raw in items:
        listing = Listing.model_validate(raw)
        if filter_reason(listing, config, now, since=now) is None:
            payload = payload_for(listing, config)
            cache_key(payload, config.ai.model)
            kept += 1
    return kept


for raw in items[:200]:
    listing = Listing.model_validate(raw)
    if filter_reason(listing, config, now, since=now) is None:
        payload = payload_for(listing, config)
        cache_key(payload, config.ai.model)

started = time.perf_counter()
kept = process()
seconds = time.perf_counter() - started
print(json.dumps({"items": ITEMS, "kept": kept, "seconds": seconds, "per_second": ITEMS / seconds}))
