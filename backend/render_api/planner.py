"""No provider dependency or invented layout when a model has not been configured."""

from typing import Protocol

from .editorial_models import ClarificationRequest, Plan


class Planner(Protocol):
    name: str

    def plan(self, context: dict) -> Plan | ClarificationRequest:
        """Return a validated full placement plan; never run shell or mutate source policy."""
        ...
