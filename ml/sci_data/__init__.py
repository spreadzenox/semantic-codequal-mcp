"""Donnees et orchestration locale Phase 2/3 (splits anti-leakage, file SQLite, sandbox)."""

from .queue import (
    HostResourceGuard,
    HostResources,
    Job,
    JobQueue,
    JobSpec,
    Lease,
    ProjectQuota,
    QuotaDecision,
)
from .sandbox import SandboxResult, SandboxSpec, build_docker_command, run_sandbox
from .splits import (
    LeakageError,
    LeakageReport,
    SplitAssignment,
    assign_incremental,
    assign_splits,
    build_identity_components,
    verify_zero_leakage,
)

__all__ = [
    "HostResourceGuard",
    "HostResources",
    "Job",
    "JobQueue",
    "JobSpec",
    "LeakageError",
    "LeakageReport",
    "Lease",
    "ProjectQuota",
    "QuotaDecision",
    "SandboxResult",
    "SandboxSpec",
    "SplitAssignment",
    "assign_incremental",
    "assign_splits",
    "build_docker_command",
    "build_identity_components",
    "run_sandbox",
    "verify_zero_leakage",
]
