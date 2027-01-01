"""Joining chunks: drop what was heard twice, and carry speaker labels over only when that is safe."""

from __future__ import annotations

from bisect import bisect_left
from collections import Counter, defaultdict

from ..matching import SequenceMatcher
from .chunks import Chunk
from .words import Word, by_word, normal

_NEAR_MS = 1500
_SHARE = 0.8
_LEAST_WORDS = 3
_DRIFT_WORDS = 6
_MOST_DRIFT_MS = 10_000
_WORTH_MS = 300
_SEVERAL = 3  # as many words in a row that only one side heard are more than a slip


class Speakers:
    """Hands out "Speaker 1", "Speaker 2".. in order of appearance."""

    def __init__(self) -> None:
        self.count = 0

    def new(self) -> str:
        self.count += 1
        return f"Speaker {self.count}"


def _blocks(old: list[Word], new: list[Word]) -> list:
    # Word by word, for a part of a recording can begin or end between "RM" and "500".
    mine, theirs = by_word(w.text for w in old), by_word(w.text for w in new)
    return SequenceMatcher(None, mine, theirs, autojunk=False).get_matching_blocks()


def _pairs(old: list[Word], new: list[Word], shift: float) -> list[tuple[int, int]]:
    """Positions of the same spoken word in both lists: same text, and nearly the same time once the shift is counted."""
    pairs = []
    for a, b, size in _blocks(old, new):
        for k in range(size):
            slack = _NEAR_MS if old[a + k].utterance is None and new[b + k].utterance is None else 6000
            if normal(old[a + k].text) and abs(old[a + k].middle + shift - new[b + k].middle) <= slack:
                pairs.append((a + k, b + k))
    return pairs


def _drift(old: list[Word], new: list[Word]) -> float:
    """How much later the new list has the words of an overlap. The clock of a model can drift over the minutes of a part, so that
    all of them are off by the same time. 0 when no single offset explains nearly all words said in the same order."""
    apart = [
        new[b + k].middle - old[a + k].middle
        for a, b, size in _blocks(old, new)
        if size >= _LEAST_WORDS
        for k in range(size)
        if old[a + k].utterance is None and new[b + k].utterance is None
    ]
    if len(apart) < _DRIFT_WORDS:
        return 0.0
    middle = sorted(apart)[len(apart) // 2]
    near = sum(abs(x - middle) <= _NEAR_MS / 2 for x in apart)
    return middle if abs(middle) <= _MOST_DRIFT_MS and near / len(apart) >= _SHARE else 0.0


def _echoes(old: list[Word], new: list[Word], pairs: list[tuple[int, int]], shift: float) -> list[tuple[int, int]]:
    """The same word at the same time in both lists, but in another order, as when two people talk at once."""
    known_old, known_new = {a for a, _ in pairs}, {b for _, b in pairs}
    waiting: dict[str, list[int]] = defaultdict(list)
    for b, text in enumerate(by_word(w.text for w in new)):
        if b not in known_new and text:
            waiting[text].append(b)
    out = []
    for a, (word, text) in enumerate(zip(old, by_word(w.text for w in old), strict=True)):
        if a in known_old:
            continue
        near = [b for b in waiting.get(text, []) if abs(new[b].middle - word.middle - shift) <= _NEAR_MS]
        if near:
            waiting[text].remove(near[0])
            out.append((a, near[0]))
    return out


def _runs(places: list[int], borders: list[int]) -> list[tuple[int, list[int]]]:
    """Places grouped by the number of borders before them."""
    out: dict[int, list[int]] = defaultdict(list)
    for place in places:
        out[bisect_left(borders, place)].append(place)
    return sorted(out.items())


def _between(count: int, borders: list[int], number: int) -> range:
    return range(borders[number - 1] + 1 if number else 0, borders[number] if number < len(borders) else count)


def _label_map(old: list[Word], new: list[Word], pairs: list[tuple[int, int]]) -> dict[str, str]:
    """Which new label is which known speaker. A label is left out unless the overlap settles it."""
    votes: dict[str, Counter[str]] = defaultdict(Counter)
    reverse: dict[str, Counter[str]] = defaultdict(Counter)
    for a, b in pairs:
        known, label = old[a].speaker, new[b].speaker
        if known and label:
            votes[label][known] += 1
            reverse[known][label] += 1
    out: dict[str, str] = {}
    for label, count in votes.items():
        known, hits = count.most_common(1)[0]
        clear = hits >= _LEAST_WORDS and hits / count.total() >= _SHARE
        # The other direction must agree too, or two people would be merged into one.
        if clear and reverse[known][label] / reverse[known].total() >= _SHARE:
            out[label] = known
    return out


def _ends_utterance(words: list[Word], at: int) -> bool:
    if words[at].utterance is None:
        return True
    return at + 1 >= len(words) or words[at + 1].utterance != words[at].utterance


def _ends_run(words: list[Word], at: int) -> bool:
    """False inside words that have one other reading together, which a cut would tear apart."""
    return at + 1 >= len(words) or words[at].reading is None or words[at + 1].reading is not words[at].reading


def _by_time(word: Word) -> int:
    """Words of one utterance stay together, because their own times are estimates."""
    return word.start_ms if word.utterance is None else word.utterance_start


def _put_right(earlier: list[Word], tail: list[Word], shift: int) -> None:
    """Move the words of the overlap to the times of the new part, whose clock has only just started, but not before others.
    A word that cannot go where it belongs has a time that is only an estimate, and says so."""
    least = max((w.start_ms for w in earlier), default=0)
    for word in tail:
        if word.utterance is None:
            word.guessed = word.guessed or word.start_ms + shift < least
            word.start_ms = max(least, word.start_ms + shift)
            word.end_ms = max(word.start_ms, word.end_ms + shift)


def join_chunk(
    done: list[Word], fresh: list[Word], chunk: Chunk, speakers: Speakers, doubts: list[int] | None = None
) -> list[Word]:
    """Append the words of a chunk. `done` already has its final speaker names; `fresh` has the model's labels.

    Models do not always list words in the order of their times, so both lists are put in order first. Every word keeps its
    own place in the result. Where only one chunk heard several words, or the chunks have no word in common, nothing is thrown
    away and the time is added to `doubts`. Where they heard one or two words differently, those are marked.
    """
    order = sorted(range(len(done)), key=lambda i: _by_time(done[i]))
    tail = [i for i in order if done[i].end_ms >= chunk.start_ms]
    old = [done[i] for i in tail]
    new_order = sorted(range(len(fresh)), key=lambda i: _by_time(fresh[i]))
    until = lambda end: [fresh[i] for i in new_order if _by_time(fresh[i]) <= end]  # noqa: E731
    shift = _drift(old, until(chunk.cut_ms + _MOST_DRIFT_MS)) if chunk.index else 0.0
    edge = chunk.cut_ms + max(0.0, shift)  # what the new clock showed when the old part ended
    new = until(edge + 1000)
    pairs = _pairs(old, new, shift) if chunk.index else []
    if abs(shift) >= _WORTH_MS:
        _put_right([done[i] for i in order[: len(order) - len(tail)]] if tail else [], old, round(shift))
        shift = 0.0
    names = _label_map(old, new, pairs)

    # Splice at a word both chunks heard, as near as possible to the cut, away from the clipped edges.
    dropped: set[int] = set()
    skipped: set[int] = set()
    before: dict[int, list[Word]] = {}  # words of the new chunk that go before this one of `done`
    after: dict[int, list[Word]] = {}  # words of `done` that go behind this one of the new chunk; -1: before all of them
    if pairs:
        wanted = chunk.cut_ms - 5000
        # Where only utterance times exist, prefer the end of an utterance so that none is torn in two.
        uncut = [p for p in pairs if _ends_run(old, p[0]) and _ends_run(new, p[1])] or pairs
        whole = [p for p in uncut if _ends_utterance(old, p[0]) and _ends_utterance(new, p[1])]
        a, b = min(whole or uncut, key=lambda p: abs(old[p[0]].middle - wanted))
        dropped = set(tail[a + 1 :])
        skipped = set(new_order[: b + 1])
        echoes = _echoes(old, new, pairs, shift)
        # Two people talking at once can be listed in another order. What is kept on one side must go on the other.
        for p, q in echoes:
            if p <= a and q > b:
                skipped.add(new_order[q])
            elif p > a and q <= b:
                dropped.discard(tail[p])
        in_old, in_new = [p for p, _ in pairs], [q for _, q in pairs]
        known_old, known_new = {*in_old, *(p for p, _ in echoes)}, {*in_new, *(q for _, q in echoes)}

        def only_here(run: list[Word], rivals: list[Word]) -> bool:
            """Whether words that this side alone heard must stay."""
            if len(run) >= _SEVERAL:
                if doubts is not None:
                    doubts.append(run[0].start_ms)
                return True
            for word in rivals or run:
                word.differs = True
            return not rivals

        for number, places in _runs([p for p in range(a + 1, len(old)) if p not in known_old], in_old):
            rivals = [new[q] for q in _between(len(new), in_new, number) if q not in known_new and new[q].middle < edge]
            if only_here([old[p] for p in places], rivals):
                q = in_new[number - 1]
                after[new_order[q] if q > b else -1] = [old[p] for p in places]
        for number, places in _runs([q for q in range(b) if q not in known_new], in_new):
            rivals = [old[p] for p in _between(len(old), in_old, number) if p not in known_old]
            if only_here([new[q] for q in places], rivals):
                before[tail[in_old[number]]] = [new[q] for q in places]
    elif chunk.index:
        inside = (chunk.start_ms + 1000, chunk.cut_ms - 1000)
        if doubts is not None and any(inside[0] < w.middle < inside[1] for w in (*old, *new)):
            doubts.append(chunk.cut_ms)
    kept = [w for i, w in enumerate(fresh) if i not in skipped]
    extra = [w for place in sorted(before) for w in before[place]]
    unsafe: set[str] = set()
    settled = set(names)
    earlier = speakers.count > 0
    for word in (*extra, *kept):
        if word.speaker is None:
            continue
        label = word.speaker
        if label not in names:
            names[label] = speakers.new()
            if earlier:
                unsafe.add(label)
        word.speaker = names[label]
        # A label that a second request brought is safe only when this overlap says whose it is.
        word.unsafe_speaker = label in unsafe or (word.unsafe_speaker and label not in settled)
    out: list[Word] = []
    for i, word in enumerate(done):
        out += before.get(i, []) + ([word] if i not in dropped else [])
    out += after.get(-1, [])
    for i, word in enumerate(fresh):
        out += ([word] if i not in skipped else []) + after.get(i, [])
    return out
