"""ZeroCall: embedded adaptive inference-elimination engine (Rust core, thin Python SDK)."""
from ._api import Candidate, Engine, Report, Task
from ._types import Policy, Schema, ZeroCallError

__version__ = "0.1.0"
__all__ = ["Engine", "Task", "Candidate", "Report", "Schema", "Policy", "ZeroCallError", "__version__"]
