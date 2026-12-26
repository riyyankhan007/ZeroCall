"""Stub callback for format illustration ONLY -- not a provider.

Real mode in benchmarks/real_workload.py refuses to load callbacks from
this fixtures directory, so this can never be passed off as a real
provider function. Copy the shape, not the body: your real callback is
your existing function, unchanged.
"""


def extract_invoice(text):
    """Pretend provider call. Returns a fixed fallback for every input."""
    return {"invoice_id": "UNKNOWN", "amount_paise": -1}
