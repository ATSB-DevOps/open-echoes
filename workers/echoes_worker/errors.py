"""Errors that decide how a job ends."""

from __future__ import annotations


class JobError(Exception):
    """The job failed. `message` is shown to users, so it must hold no content."""

    def __init__(self, code: str, message: str, retryable: bool = False):
        super().__init__(code)
        self.code = code
        self.message = message
        self.retryable = retryable


class Cancelled(Exception):
    """A user cancelled the job."""


class LeaseLost(Exception):
    """The job no longer belongs to this worker. Say nothing more about it."""


class ShuttingDown(Exception):
    """The process was asked to stop and the grace period is over."""
