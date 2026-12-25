"""ZeroCall: embedded adaptive inference-elimination engine (Rust core, thin Python SDK).

Label provenance: ``fit`` defaults to teacher labels (propose-only);
``evaluate`` requires an explicit ``label_source`` -- ``"gold"`` (independently
verified, the only source that can approve serving) or ``"teacher"``
(diagnostic only). See docs/adr/ADR-010.md.
"""
from ._api import Candidate, Engine, Example, Report, Task
from ._types import LabelSource, Mode, Policy, Schema, ZeroCallError

__version__ = "0.1.0"
__all__ = ["Engine", "Task", "Candidate", "Report", "Schema", "Policy",
           "ZeroCallError", "LabelSource", "Mode", "Example", "__version__"]
