class ZeroCallError(ValueError):
    """Typed configuration/evidence error from the native engine."""

class Schema(dict):
    """Fixed output schema: {"invoice_id": "string", "amount_paise": "int"}."""
    def __init__(self, fields):
        super().__init__(fields)
        if not self:
            raise ZeroCallError("schema must declare at least one field")
        if len(self) > 16:
            raise ZeroCallError("schema exceeds 16 fields")
        for k, v in self.items():
            if not isinstance(k, str) or not k:
                raise ZeroCallError(f"invalid field name {k!r}")
            if v not in ("string", "int"):
                raise ZeroCallError(f"unsupported field type {v!r}; only string/int in v0.1")

class Policy:
    def __init__(self, mode="off", max_input_bytes=65536, retain_observed=False):
        if mode not in ("off", "observe", "shadow", "serve"):
            raise ZeroCallError(f"unknown mode {mode!r}")
        if isinstance(max_input_bytes, bool) or not isinstance(max_input_bytes, int):
            raise ZeroCallError("max_input_bytes must be an int (bool is not int)")
        if not 1 <= max_input_bytes <= 1_048_576:
            raise ZeroCallError("max_input_bytes must be in 1..=1048576")
        if not isinstance(retain_observed, bool):
            raise ZeroCallError("retain_observed must be bool")
        self.mode = mode
        self.max_input_bytes = max_input_bytes
        # Raw example retention requires explicit opt-in, separate from observe mode.
        self.retain_observed = retain_observed
    def copy(self):
        return Policy(self.mode, self.max_input_bytes, self.retain_observed)
