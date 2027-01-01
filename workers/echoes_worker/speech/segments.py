"""From words to segments: break on a new speaker, a pause over 1.2 s, 30 s / 60 words, or words that another call heard."""

from __future__ import annotations

import itertools
from collections import Counter

import numpy as np

from ..readings import MOST_CHARS, share, tidy
from .audio import FRAME_MS, LOW_DB
from .compare import inside
from .words import PAUSE_MS, Reading, Word, join

MAX_MS = 30_000
MAX_WORDS = 60
_STUCK = 3  # as many words in a row with one start time: the model's clock stood still
_ENDS = ".?!。？！…"


def _limit_cut(group: list[Word]) -> int:
    """A full segment is cut after its last finished sentence if that leaves a useful part, else at the limit."""
    for i in range(len(group) - 1, len(group) // 2, -1):
        if group[i - 1].text.rstrip("\"')”’」")[-1:] in _ENDS:
            return i
    return len(group)


def _stuck(words: list[Word]) -> bool:
    count = 1
    for before, word in itertools.pairwise(words):
        count = count + 1 if word.start_ms == before.start_ms else 1
        if count >= _STUCK:
            return True
    return False


def group(words: list[Word]) -> list[list[Word]]:
    groups: list[list[Word]] = []
    now: list[Word] = []
    for word in words:
        if now:
            last = now[-1]
            if word.utterance is not None or last.utterance is not None:
                new = word.utterance != last.utterance
            else:
                new = word.start_ms - last.end_ms > PAUSE_MS
            new = new or any(not one.ahead for one in last.alone) or any(one.ahead for one in word.alone)
            new = new or word.speaker != last.speaker or word.second_request != last.second_request
            # A segment names the calls that heard it, so it cannot go on into words that another call heard.
            if new or word.call != last.call or word.second_call != last.second_call:
                groups.append(now)
                now = []
            elif word.end_ms - now[0].start_ms > MAX_MS or len(now) >= MAX_WORDS:
                at = _limit_cut(now)
                groups.append(now[:at])
                now = now[at:]
        now.append(word)
    if now:
        groups.append(now)
    return groups


def _other_readings(groups: list[list[Word]]) -> tuple[dict[int, dict], list[Reading]]:
    """The fields for the other reading, by the id of the word, and the readings of which not everything fits in there.

    A run that goes over several segments, or has words of another request inside, is shared out over its parts in order, so that
    whoever takes the other reading everywhere has every word of it once."""
    places: dict[Reading, list[list[Word]]] = {}
    for part in groups:
        for reading, words in itertools.groupby(part, key=lambda w: w.reading):
            if reading:
                places.setdefault(reading, []).append(list(words))
    fields: dict[int, dict] = {}
    long: list[Reading] = []
    for reading, runs in places.items():
        whole, at = sum(map(len, runs)), 0
        for words in runs:
            said = reading.said[len(reading.said) * at // whole : len(reading.said) * (at + len(words)) // whole]
            place = iter(words)
            for size, text in share(len(words), said):
                fields[id(next(place))] = {"alt": tidy(text), "alt_from": "second_model"}
                fields.update((id(next(place)), {"alt_span": True}) for _ in range(size - 1))
                if len(text) > MOST_CHARS and reading not in long:
                    long.append(reading)
            at += len(words)
    return fields, long


def _cut(start: int, end: int, stretched: list) -> int:
    """No word takes half a minute. Whoever checks it gets the first 30 s, and a warning with the time that the model gave."""
    if end - start <= MAX_MS:
        return end
    stretched.append([start, end])
    return start + MAX_MS


def _second_only(run: list[Word], speaker: str | None, stretched: list, low: int = 0, high: int | None = None) -> list[dict]:
    """What only the second model heard and has no place beside the words of the first: lines of their own. They stay between low
    and high, the lines of the first model around them, also when the clock of the second one is wrong."""
    out = []
    for part in group(run):
        start, end, moved = inside(part, low, high)
        rough = moved or part[0].utterance is not None or end - start > MAX_MS
        end = _cut(start, end, stretched)
        low = end
        languages = Counter(w.language for w in part if w.language)
        segment = {
            "start_ms": start,
            "end_ms": end,
            "speaker": speaker,
            "language": languages.most_common(1)[0][0] if languages else None,
            "text": join([w.text for w in part]),
            "words": [
                {"t": w.text, "s": start, "e": end, "d": True}
                if rough
                else {"t": w.text, "s": min(max(w.start_ms, start), end), "e": min(max(w.end_ms, start), end), "d": True}
                for w in part
            ],
            "flags": ["disagreement", "second_model_only"] + (["no_timing"] if rough else []),
            "model_call_id": part[0].call,
        }
        out.append(segment)
    return out


def build(words: list[Word], db: np.ndarray, channel: str | None = None, stretched: list | None = None) -> list[dict]:
    """`channel` is the speaker of words that only the second model heard, whose own labels mean nothing here. `stretched` takes
    the times of single words that a model stretched over more than 30 s, as it gave them. The segment itself is cut to 30 s."""
    stretched = [] if stretched is None else stretched
    groups = group(words)
    readings, long = _other_readings(groups)
    out = [segment for reading in long for segment in _second_only(reading.words, channel, stretched)]
    lines: list[dict] = []
    for part in groups:
        first, last = part[0], part[-1]
        rough = first.utterance is not None
        if rough:
            # A chunk border can cut an utterance; then the estimated word time is the better edge.
            start = max(first.utterance_start, min(first.start_ms, first.utterance_end))
            end = min(last.utterance_end, max(last.end_ms, start))
        else:
            start, end = min(w.start_ms for w in part), max(w.end_ms for w in part)
            rough = any(w.guessed for w in part) or _stuck(part)
        loud = db[start // FRAME_MS : end // FRAME_MS + 1]
        rough = rough or end - start > MAX_MS
        end = _cut(start, end, stretched)
        flags = []
        if any(w.differs for w in part):
            flags.append("disagreement")
        if rough:
            flags.append("no_timing")
        if any(w.unsafe_speaker for w in part):
            flags.append("new_speaker_label")
        if len(loud) and float(np.percentile(loud, 90)) < LOW_DB:
            flags.append("low_audio")
        if any(w.second_request for w in part):
            flags.append("second_request")
        languages = Counter(w.language for w in part if w.language)
        words_out = []
        for w in part:
            entry = {"t": w.text, "s": start if rough else w.start_ms, "e": end if rough else w.end_ms}
            if w.differs:
                entry["d"] = True
            words_out.append(entry | readings.get(id(w), {}))
        segment = {
            "start_ms": start,
            "end_ms": end,
            "speaker": first.speaker,
            "language": languages.most_common(1)[0][0] if languages else None,
            "text": join([w.text for w in part]),
            "words": words_out,
            "flags": flags,
            "model_call_id": first.call,
        }
        if first.second_call:
            segment["second_model_call_id"] = first.second_call
        lines.append(segment)
    here = {id(w) for w in words}
    for number, part in enumerate(groups):
        between = {
            True: (max((line["end_ms"] for line in lines[:number]), default=0), lines[number]["start_ms"]),
            False: (lines[number]["end_ms"], lines[number + 1]["start_ms"] if number + 1 < len(lines) else None),
        }
        for one in (one for w in part for one in w.alone):
            low, high = between[one.ahead]
            who = channel or (one.like.speaker if one.like and id(one.like) in here else None)
            some = _second_only(one.words, who, stretched, low, high)
            between[one.ahead] = some[-1]["end_ms"], high
            out += some
    return out + lines
