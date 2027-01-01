"""What a reviewer must know about a source (contract section 15). Codes and numbers only, never content."""

from __future__ import annotations

SERIOUS = {
    "media_incomplete",
    "media_damaged",
    "numbers_differ",
    "page_styles_not_read",
    "text_layer_unreliable",
    "no_words_found",
    "page_images_not_read",
    "formula_results_missing",
    "embedded_content_skipped",
    "encoding_guessed",
    "other_audio_tracks",
    "second_model_heard_more",
    "join_uncertain",
    "form_not_read",
    "pictures_not_read",
    "text_layer_from_scan",
    "speech_without_words",
    "faint_words_unsure",
    "words_stretched",
    "tracked_changes",
    "hidden_content",
    "struck_out",
    "corrections_not_written",
    "corrections_outdated",
    "text_not_read",
    "cues_damaged",
    "drawings_not_read",
    "file_repaired",
    "marks_not_decided",
    "looks_not_decided",
    "cells_not_decided",
    "formulas_not_judged",
    "lines_not_translated",
    "ticks_to_compare",
    "tables_unsure",
}


class Notices:
    """Warnings of one job, each code once. The order of first mention is kept."""

    def __init__(self, found: list[dict] | None = None) -> None:
        self._found: dict[str, dict] = {}
        self.extend(found or [])

    def add(self, code: str, **params: object) -> None:
        known = self._found.setdefault(code, {})
        for name, value in params.items():
            old = known.get(name)
            if isinstance(old, list) and isinstance(value, list):
                value = sorted(old + [v for v in value if v not in old])
            known[name] = value

    def extend(self, found: list[dict]) -> None:
        for one in found:
            self.add(one["code"], **one.get("params", {}))

    def list(self) -> list[dict]:
        return [
            {"code": code, "serious": code in SERIOUS} | ({"params": params} if params else {})
            for code, params in self._found.items()
        ]
