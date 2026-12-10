"""A screen's title made from its key, when neither the screens option nor the manifest gives one (contract/SPEC.md,
"Screens")."""

from __future__ import annotations

import re

def _words(part: str) -> str:
    """camelCase and acronyms into words (newSession, APIKeys), keeping iOS and iPhone whole (SPEC.md, "Screens")."""
    part = re.sub(r"(^|[^A-Za-z0-9])([a-z])([A-Z])", "\\1\\2\x1f\\3", part)
    part = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", part)
    part = re.sub(r"([A-Z])([A-Z][a-z])", r"\1 \2", part)
    return re.sub(r"[-_ ]+", " ", part.replace("\x1f", "")).strip(" ")


def humanize(segments: list[str]) -> str:
    """`["billing", "free"]` → "Billing, free"; `["newSession"]` → "New session"."""
    lead = True
    parts = []
    for segment in segments:
        words = []
        for word in _words(segment).split(" "):
            keep = lead or not re.fullmatch(r"[A-Z][a-z0-9]+", word)
            if word != "":
                lead = False
            words.append(word if keep else word.lower())
        parts.append(" ".join(words))
    text = ", ".join(parts)
    # A first word with a capital after its first letter (iOS, iPhone, eBay) keeps its case.
    if re.match(r"[^ ,]+?[A-Z]", text):
        return text
    return text[:1].upper() + text[1:]
