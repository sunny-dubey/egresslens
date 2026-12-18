"""Formatting helpers: no network, so the prefilter skips this file."""

from decimal import Decimal


def cents(amount: Decimal) -> int:
    return int(amount * 100)
