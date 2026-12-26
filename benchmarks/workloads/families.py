"""Three generated workload families for ZeroCall mechanics benchmarks.

HONESTY / LICENSING: every record here is generated in this file from a
seeded RNG (gold labels by construction). No external dataset is used,
so there is no third-party data licence to comply with and nothing here
is real-world data. The "provider" callback is a deterministic regex
parser simulating an LLM extraction call; no real provider is called
and no charges are incurred. Results measure coverage / accuracy /
latency / call-accounting mechanics only and do NOT satisfy RG-03
(real repetitive workload + real provider), which remains BLOCKED.

Each family has 3 stable "known" formats (trained), 1 untrained
"new" format and corrupted variants (extra line / changed label /
forwarded prefix) in live traffic. The handwritten-regex baseline is
written for the known formats only -- that is what a human maintaining
parsers would have before the new format appears. The simulated
provider generalises across all formats, which is the property a real
LLM callback would have and a learned rule deliberately does not.

Schemas use only ZeroCall v0.1 field kinds (string/int). Every field
value occurs exactly once in its rendered text (checked at generation;
ambiguous records are regenerated), because token alignment is
ambiguous otherwise and learning correctly abstains.
"""
from __future__ import annotations

import random
import re
import string

LETTERS = string.ascii_uppercase


def _code(rng, prefix, n=6):
    return prefix + "".join(rng.choice(LETTERS) for _ in range(n))


def _unambiguous(text, record):
    return all(text.count(str(record[k])) == 1 for k in record)


def corrupt(text, rng):
    """Extra line, changed label, or forwarded prefix (provider still
    extracts; anchored regex and learned rules should abstain)."""
    kind = rng.randrange(3)
    if kind == 0:
        return text + "\nNote: please review manually"
    if kind == 1:
        changed = (text.replace("service=", "svc_name=")
                   .replace("svc:", "name:")
                   .replace("category=", "group=").replace("cat:", "group:")
                   .replace("event=", "kind=").replace("env:", "stage:"))
        # Sentence formats carry no label to change; prefix instead so
        # corruption is never a silent no-op.
        return changed if changed != text else "FWD: " + text
    return "FWD: " + text


class Family:
    name = ""
    schema = {}
    known_formats = ("a", "b", "c")

    def record(self, rng):
        raise NotImplementedError

    def render(self, fmt, r):
        raise NotImplementedError

    def regex_parse(self, text):
        """Handwritten baseline: known formats only, else abstain (None)."""
        raise NotImplementedError

    def provider_parse(self, text):
        """Simulated provider: generalises to new/corrupted formats."""
        raise NotImplementedError

    def generate(self, fmt, n, rng, seen):
        out = []
        while len(out) < n:
            r = self.record(rng)
            text = self.render(fmt, r)
            if text in seen or not _unambiguous(text, r):
                continue
            seen.add(text)
            out.append((text, r))
        return out


# --- 1. log extraction -------------------------------------------------------
class LogExtraction(Family):
    name = "log_extraction"
    schema = {"request_id": "string", "service": "string",
              "region": "string", "status_code": "int",
              "duration_us": "int", "bytes_sent": "int"}
    SERVICES = ["auth-api", "billing-api", "search-api", "orders-api",
                "notify-api", "media-api"]
    REGIONS = ["ap-south", "eu-west", "us-east", "ap-north", "eu-north"]

    def record(self, rng):
        return {"request_id": _code(rng, "REQ-"),
                "service": rng.choice(self.SERVICES),
                "region": rng.choice(self.REGIONS),
                "status_code": rng.choice(
                    [200, 201, 204, 301, 400, 401, 403, 404, 409, 429,
                     500, 502, 503, 504]),
                "duration_us": rng.randint(10000, 999999),
                "bytes_sent": rng.randint(1000, 999999)}

    def render(self, fmt, r):
        if fmt == "a":
            return (f"level=INFO service={r['service']} region={r['region']} "
                    f"req={r['request_id']} status={r['status_code']} "
                    f"duration_us={r['duration_us']} bytes={r['bytes_sent']}")
        if fmt == "b":
            return (f"[INFO] {r['service']} {r['region']} {r['request_id']} "
                    f"status {r['status_code']} took {r['duration_us']} us "
                    f"sent {r['bytes_sent']} bytes")
        if fmt == "c":
            return (f"svc:{r['service']};region:{r['region']};"
                    f"id:{r['request_id']};code:{r['status_code']};"
                    f"us:{r['duration_us']};bytes:{r['bytes_sent']}")
        if fmt == "new":
            return (f"Request {r['request_id']} to {r['service']} "
                    f"({r['region']}) finished {r['status_code']} in "
                    f"{r['duration_us']} microseconds, {r['bytes_sent']} bytes.")
        raise ValueError(fmt)

    _KNOWN = [
        re.compile(r"level=INFO service=(?P<service>\S+) region=(?P<region>\S+) "
                   r"req=(?P<request_id>REQ-[A-Z]+) status=(?P<status_code>\d+) "
                   r"duration_us=(?P<duration_us>\d+) bytes=(?P<bytes_sent>\d+)"),
        re.compile(r"\[INFO\] (?P<service>\S+) (?P<region>\S+) "
                   r"(?P<request_id>REQ-[A-Z]+) status (?P<status_code>\d+) "
                   r"took (?P<duration_us>\d+) us sent (?P<bytes_sent>\d+) bytes"),
        re.compile(r"svc:(?P<service>[^;]+);region:(?P<region>[^;]+);"
                   r"id:(?P<request_id>REQ-[A-Z]+);code:(?P<status_code>\d+);"
                   r"us:(?P<duration_us>\d+);bytes:(?P<bytes_sent>\d+)"),
    ]

    def _typed(self, groups):
        return {k: int(v) if self.schema[k] == "int" else v
                for k, v in groups.items()}

    def regex_parse(self, text):
        for pat in self._KNOWN:
            m = pat.fullmatch(text)
            if m:
                return self._typed(m.groupdict())
        return None

    def provider_parse(self, text):
        pats = {
            "request_id": r"(REQ-[A-Z]+)",
            "service": r"\b(" + "|".join(self.SERVICES) + r")\b",
            "region": r"\b(" + "|".join(self.REGIONS) + r")\b",
            "status_code": r"(?:status[= ]|code:|finished )(\d{3})\b",
            "duration_us": r"(?:duration_us=|took |us:|in )(\d+)(?: us| microseconds|;| )",
            "bytes_sent": r"(?:bytes[=:]|sent |, )(\d+)(?: bytes|\s|$)",
        }
        out = {}
        for field, pat in pats.items():
            m = re.search(pat, text)
            if not m:
                raise ValueError(f"simulated provider could not extract {field}")
            out[field] = int(m.group(1)) if self.schema[field] == "int" else m.group(1)
        return out


# --- 2. e-commerce normalization ---------------------------------------------
class EcommerceNormalization(Family):
    name = "ecommerce_normalization"
    schema = {"sku": "string", "category": "string", "warehouse": "string",
              "price_paise": "int", "stock_units": "int",
              "weight_grams": "int"}
    CATEGORIES = ["home-kitchen", "sports-outdoors", "beauty-care",
                  "toys-games", "auto-accessories", "pet-supplies"]
    WAREHOUSES = ["WH-BLRA", "WH-MUMB", "WH-DELH", "WH-PUNE", "WH-HYDR"]

    def record(self, rng):
        return {"sku": _code(rng, "SKU-"),
                "category": rng.choice(self.CATEGORIES),
                "warehouse": rng.choice(self.WAREHOUSES),
                "price_paise": rng.randint(10000, 9999999),
                "stock_units": rng.randint(100, 9999),
                "weight_grams": rng.randint(100, 50000)}

    def render(self, fmt, r):
        if fmt == "a":
            return (f"{r['sku']} | category={r['category']} | "
                    f"warehouse={r['warehouse']} | price_paise={r['price_paise']} | "
                    f"stock={r['stock_units']} | weight_g={r['weight_grams']}")
        if fmt == "b":
            return (f"Product {r['sku']} in {r['category']} at {r['warehouse']} "
                    f"costs {r['price_paise']} paise, {r['stock_units']} in stock, "
                    f"weighs {r['weight_grams']} grams")
        if fmt == "c":
            return (f"sku:{r['sku']};cat:{r['category']};wh:{r['warehouse']};"
                    f"price:{r['price_paise']};stock:{r['stock_units']};"
                    f"grams:{r['weight_grams']}")
        if fmt == "new":
            return (f"Listing: {r['category']} item {r['sku']} "
                    f"({r['warehouse']}) - {r['price_paise']} paise, "
                    f"stock {r['stock_units']}, {r['weight_grams']} g")
        raise ValueError(fmt)

    _KNOWN = [
        re.compile(r"(?P<sku>SKU-[A-Z]+) \| category=(?P<category>\S+) \| "
                   r"warehouse=(?P<warehouse>\S+) \| price_paise=(?P<price_paise>\d+) \| "
                   r"stock=(?P<stock_units>\d+) \| weight_g=(?P<weight_grams>\d+)"),
        re.compile(r"Product (?P<sku>SKU-[A-Z]+) in (?P<category>\S+) at "
                   r"(?P<warehouse>\S+) costs (?P<price_paise>\d+) paise, "
                   r"(?P<stock_units>\d+) in stock, weighs (?P<weight_grams>\d+) grams"),
        re.compile(r"sku:(?P<sku>SKU-[A-Z]+);cat:(?P<category>[^;]+);"
                   r"wh:(?P<warehouse>[^;]+);price:(?P<price_paise>\d+);"
                   r"stock:(?P<stock_units>\d+);grams:(?P<weight_grams>\d+)"),
    ]

    def _typed(self, groups):
        return {k: int(v) if self.schema[k] == "int" else v
                for k, v in groups.items()}

    def regex_parse(self, text):
        for pat in self._KNOWN:
            m = pat.fullmatch(text)
            if m:
                return self._typed(m.groupdict())
        return None

    def provider_parse(self, text):
        pats = {
            "sku": r"(SKU-[A-Z]+)",
            "category": r"\b(" + "|".join(self.CATEGORIES) + r")\b",
            "warehouse": r"\b(" + "|".join(self.WAREHOUSES) + r")\b",
            "price_paise": r"(?:price_paise=|costs |price:| - )(\d+)(?: paise|;| \|)",
            "stock_units": r"(?:stock[=:]|stock )(\d+)|, (\d+) in stock",
            "weight_grams": r"(?:weight_g=|weighs |grams:)(\d+)|, (\d+) g(?:\s|$)",
        }
        out = {}
        for field, pat in pats.items():
            m = re.search(pat, text)
            if not m:
                raise ValueError(f"simulated provider could not extract {field}")
            value = next(g for g in m.groups() if g is not None)
            out[field] = int(value) if self.schema[field] == "int" else value
        return out


# --- 3. web / operational events ---------------------------------------------
class WebOperational(Family):
    name = "web_operational"
    schema = {"event_id": "string", "service": "string",
              "environment": "string", "build_number": "int",
              "cpu_millicores": "int", "memory_mib": "int"}
    SERVICES = ["checkout-web", "gateway-web", "profile-web", "search-web",
                "billing-web", "notify-web"]
    ENVS = ["prod", "staging", "canary", "preview"]

    def record(self, rng):
        return {"event_id": _code(rng, "EVT-"),
                "service": rng.choice(self.SERVICES),
                "environment": rng.choice(self.ENVS),
                "build_number": rng.randint(100000, 999999),
                "cpu_millicores": rng.randint(250, 16000),
                "memory_mib": rng.randint(512, 131072)}

    def render(self, fmt, r):
        if fmt == "a":
            return (f"event=deploy id={r['event_id']} service={r['service']} "
                    f"env={r['environment']} build={r['build_number']} "
                    f"cpu_m={r['cpu_millicores']} mem_mib={r['memory_mib']}")
        if fmt == "b":
            return (f"Deploy {r['event_id']} of {r['service']} to "
                    f"{r['environment']} build {r['build_number']} using "
                    f"{r['cpu_millicores']} millicores and {r['memory_mib']} MiB")
        if fmt == "c":
            return (f"id:{r['event_id']};svc:{r['service']};env:{r['environment']};"
                    f"build:{r['build_number']};cpu:{r['cpu_millicores']};"
                    f"mem:{r['memory_mib']}")
        if fmt == "new":
            return (f"Webhook: {r['service']} ({r['environment']}) "
                    f"{r['event_id']} build {r['build_number']}, "
                    f"cpu {r['cpu_millicores']}m, memory {r['memory_mib']}MiB")
        raise ValueError(fmt)

    _KNOWN = [
        re.compile(r"event=deploy id=(?P<event_id>EVT-[A-Z]+) "
                   r"service=(?P<service>\S+) env=(?P<environment>\S+) "
                   r"build=(?P<build_number>\d+) cpu_m=(?P<cpu_millicores>\d+) "
                   r"mem_mib=(?P<memory_mib>\d+)"),
        re.compile(r"Deploy (?P<event_id>EVT-[A-Z]+) of (?P<service>\S+) to "
                   r"(?P<environment>\S+) build (?P<build_number>\d+) using "
                   r"(?P<cpu_millicores>\d+) millicores and "
                   r"(?P<memory_mib>\d+) MiB"),
        re.compile(r"id:(?P<event_id>EVT-[A-Z]+);svc:(?P<service>[^;]+);"
                   r"env:(?P<environment>[^;]+);build:(?P<build_number>\d+);"
                   r"cpu:(?P<cpu_millicores>\d+);mem:(?P<memory_mib>\d+)"),
    ]

    def _typed(self, groups):
        return {k: int(v) if self.schema[k] == "int" else v
                for k, v in groups.items()}

    def regex_parse(self, text):
        for pat in self._KNOWN:
            m = pat.fullmatch(text)
            if m:
                return self._typed(m.groupdict())
        return None

    def provider_parse(self, text):
        pats = {
            "event_id": r"(EVT-[A-Z]+)",
            "service": r"\b(" + "|".join(self.SERVICES) + r")\b",
            "environment": r"\b(" + "|".join(self.ENVS) + r")\b",
            "build_number": r"build[= :](\d+)",
            "cpu_millicores": r"(?:cpu_m=|using |cpu[: ])(\d+)(?: millicores|m[,;]|;|\s)",
            "memory_mib": r"(?:mem_mib=|and |mem:|memory )(\d+)(?: MiB|MiB|\s|$)",
        }
        out = {}
        for field, pat in pats.items():
            m = re.search(pat, text)
            if not m:
                raise ValueError(f"simulated provider could not extract {field}")
            out[field] = int(m.group(1)) if self.schema[field] == "int" else m.group(1)
        return out


FAMILIES = [LogExtraction(), EcommerceNormalization(), WebOperational()]
