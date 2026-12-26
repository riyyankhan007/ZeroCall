"""Public value types for the ZeroCall Python SDK (thin facade; engine is Rust)."""
from typing import Literal, Mapping

#: Provenance of a batch of labels. "gold" is an explicit assertion by the
#: caller that labels are independently verified; only gold evaluation can
#: approve serving. "teacher" labels (e.g. model/provider output) may
#: propose and shadow but can never approve. See docs/adr/ADR-010.md.
LabelSource = Literal["gold", "teacher"]
Mode = Literal["off", "observe", "shadow", "serve"]


class ZeroCallError(ValueError):
    """Typed configuration/evidence error from the native engine."""

class Schema(dict):
    """Fixed output schema: {"invoice_id": "string", "amount_paise": "int"}."""
    def __init__(self, fields: Mapping[str, str]):
        # Exact-type policy: a plain dict or a Schema; dict subclasses
        # and str subclasses for names/types are rejected, not coerced.
        if type(fields) not in (dict, Schema):
            raise ZeroCallError(
                'schema must be a mapping like {"invoice_id": "string", "amount_paise": "int"}')
        super().__init__(fields)
        if not self:
            raise ZeroCallError("schema must declare at least one field")
        if len(self) > 16:
            raise ZeroCallError("schema exceeds 16 fields")
        for k, v in self.items():
            if type(k) is not str or not k:
                raise ZeroCallError(f"invalid field name {k!r}")
            if type(v) is not str or v not in ("string", "int"):
                raise ZeroCallError(f"unsupported field type {v!r}; only string/int in v0.1")

class Policy:
    """Engine policy. Snapshotted by Engine: mutating this object afterwards
    has no effect. Retention of raw observed examples is off by default and
    requires explicit retain_observed=True (separate from observe mode)."""

    def __init__(self, mode: Mode = "off", max_input_bytes: int = 65536,
                 retain_observed: bool = False):
        if type(mode) is not str or mode not in ("off", "observe", "shadow", "serve"):
            raise ZeroCallError(f"unknown mode {mode!r}; expected one of: off, observe, shadow, serve")
        if type(max_input_bytes) is not int:
            raise ZeroCallError("max_input_bytes must be an exact int (bool/subclasses are not int)")
        if not 1 <= max_input_bytes <= 1_048_576:
            raise ZeroCallError("max_input_bytes must be in 1..=1048576")
        if type(retain_observed) is not bool:
            raise ZeroCallError("retain_observed must be an exact bool")
        self.mode = mode
        self.max_input_bytes = max_input_bytes
        # Raw example retention requires explicit opt-in, separate from observe mode.
        self.retain_observed = retain_observed
    def copy(self) -> "Policy":
        return Policy(self.mode, self.max_input_bytes, self.retain_observed)

    def __repr__(self) -> str:
        return (f"Policy(mode={self.mode!r}, max_input_bytes={self.max_input_bytes}, "
                f"retain_observed={self.retain_observed})")
