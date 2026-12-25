class ZeroCallError(ValueError):
    """Typed configuration/evidence error from the native engine."""

class Schema(dict):
    """Fixed output schema: {"invoice_id": "string", "amount_paise": "int"}."""
    def __init__(self, fields):
        super().__init__(fields)
        for v in self.values():
            if v not in ("string", "int"):
                raise ZeroCallError(f"unsupported field type {v!r}; only string/int in v0.1")

class Policy:
    def __init__(self, mode="off", max_input_bytes=65536, retain_observed=False):
        if mode not in ("off", "observe", "shadow", "serve"):
            raise ZeroCallError(f"unknown mode {mode!r}")
        self.mode = mode
        self.max_input_bytes = max_input_bytes
        # Raw example retention requires explicit opt-in, separate from observe mode.
        self.retain_observed = retain_observed
