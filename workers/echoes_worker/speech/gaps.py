"""Stretches of a recording in which somebody seems to speak but no words were returned (contract sections 24 and 25)."""

from __future__ import annotations

import itertools
from bisect import bisect_right
from collections.abc import Callable

import numpy as np

from ..matching import SequenceMatcher
from . import chunks
from .audio import FRAME, FRAME_MS, RATE, SILENT_DB
from .compare import make_room
from .merge import _by_time, _label_map
from .words import Word, by_word, normal

LEAST_MS = 20_000
LAST_MS = 8_000  # at the very end, where an answer that was cut short looks like a recording that ends
WHOLE_MS = 2_000  # in a part for which the answer was empty
_PAUSE_MS = 3_000
_AROUND_MS = 600
_BLOCK = 33  # frames, about a second
_CONTEXT_MS = 15_000
_MOST_CONTEXT_MS = 60_000
_TOGETHER_MS = 60_000  # stretches of one hole that are nearer than this go in one request
_NEAR_MS = 1500
_NEAR_ROUGH_MS = 6000  # where a model gives times for whole sentences only
_EDGE_MS = 1000
_ALIKE = 3  # as many words in a row are recognised even at another time
_LOUDER_DB = 10


def _speechlike(
    sound: np.ndarray, loud: np.ndarray, first: int, last: int, floor: float, elsewhere: np.ndarray | None = None
) -> list[tuple[int, int]]:
    """Runs of blocks between two frames that sound like speech, pauses included. `elsewhere` marks frames that hold the voice
    of the other microphone.

    Speech goes up and down many times in a second, has a pitch, and changes its colour. Hum, wind, rain and engines lack the
    first or the second; dial tones and alarms the third. Music can pass: then a person has to say that it is only music.
    """
    runs: list[list[int]] = []
    colours: list[list[np.ndarray]] = []
    window = np.hanning(FRAME)
    pitch = np.arange(FRAME // 2 + 1) * RATE / FRAME
    band = (pitch >= 80) & (pitch <= 4000)
    for at in range(first, last - _BLOCK + 1, _BLOCK):
        level = loud[at : at + _BLOCK]
        high, low = np.percentile(level, 90), np.percentile(level, 10)
        active = level > high - 12
        if high < floor or high - low < 8 or active.mean() < 0.25:
            continue
        if elsewhere is not None and elsewhere[at : at + _BLOCK][active].mean() > 0.5:
            continue
        frames = sound[at * FRAME : (at + _BLOCK) * FRAME].astype(np.float32).reshape(_BLOCK, FRAME) / 32768
        power = np.abs(np.fft.rfft(frames * window, axis=1))[:, band] ** 2 + 1e-15
        strong = power[level > high - 6]
        if float((np.exp(np.log(strong).mean(axis=1)) / strong.mean(axis=1)).mean()) > 0.25:
            continue  # noise: all pitches alike
        colour = np.log2((power[active] * pitch[band]).sum(axis=1) / power[active].sum(axis=1))
        if runs and (at - runs[-1][1]) * FRAME_MS <= _PAUSE_MS:
            runs[-1][1] = at + _BLOCK
            runs[-1][2] += 1
            colours[-1].append(colour)
        else:
            runs.append([at, at + _BLOCK, 1])
            colours.append([colour])
    return [
        (a, b)
        for (a, b, count), found in zip(runs, colours, strict=True)
        if count * _BLOCK * 2 >= b - a and float(np.concatenate(found).std()) >= 0.1
    ]


def _holes(words: list[Word], start_ms: int, end_ms: int) -> list[tuple[int, int]]:
    """The times between two moments that no word covers."""
    out = []
    at = start_ms
    for first, last in sorted((min(w.start_ms, w.utterance_start or w.start_ms), max(w.end_ms, w.utterance_end)) for w in words):
        if last <= start_ms or first >= end_ms:
            continue
        if first > at:
            out.append((at, first))
        at = max(at, last)
    return [*out, (at, end_ms)] if at < end_ms else out


def wordless(
    words: list[Word],
    sound: np.ndarray,
    loud: np.ndarray,
    start_ms: int,
    end_ms: int,
    least_ms: int,
    last_ms: int | None = None,
    elsewhere: np.ndarray | None = None,
) -> list[tuple[int, int]]:
    """Where at least so much speech has no words. `last_ms` is the measure for the hole that reaches the end."""
    floor = max(SILENT_DB, float(np.percentile(loud, 95)) - 35)
    out = []
    for a, b in _holes(words, start_ms, end_ms):
        least = last_ms if last_ms is not None and b == end_ms else least_ms
        if b - a < least:
            continue
        for first, last in _speechlike(sound, loud, a // FRAME_MS, b // FRAME_MS, floor, elsewhere):
            if (last - first) * FRAME_MS >= least - 1000:
                out.append((max(a, first * FRAME_MS - _AROUND_MS), min(b, last * FRAME_MS + _AROUND_MS)))
    return out


def pieces(loud: np.ndarray, start_ms: int, end_ms: int) -> list[tuple[int, int]]:
    """A long stretch, cut at pauses into parts that a model can take."""
    out = []
    while end_ms - start_ms > chunks.MAX_MS:
        at = start_ms // FRAME_MS
        target, most = chunks.TARGET_MS // FRAME_MS, chunks.MAX_MS // FRAME_MS
        cut = chunks.best_cut(loud, at + target // 2, at + target, at + most)
        out.append((start_ms, cut * FRAME_MS))
        start_ms = cut * FRAME_MS
    return [*out, (start_ms, end_ms)]


def together(holes: list[tuple[int, int]], words: list[Word]) -> list[tuple[int, int]]:
    """Stretches between which there is no word and little time, as one."""
    out: list[tuple[int, int]] = []
    for a, b in sorted(holes):
        if out and a - out[-1][1] <= _TOGETHER_MS and not any(out[-1][1] < w.middle < a for w in words):
            out[-1] = (out[-1][0], max(b, out[-1][1]))
        else:
            out.append((a, b))
    return out


def around(held: list[Word], start_ms: int, end_ms: int, whole_ms: int) -> tuple[int, int]:
    """What to send for a stretch: 15 seconds more on both sides, and up to a minute where that holds the words of only one of
    several speakers, because the others could not be recognised in the new answer."""
    people = {w.speaker for w in held if w.speaker}

    def missing(low: int, high: int) -> bool:
        count: dict[str, int] = {}
        for word in held:
            if word.speaker and low <= word.start_ms and word.end_ms <= high:
                count[word.speaker] = count.get(word.speaker, 0) + 1
        return sum(n >= _ALIKE for n in count.values()) < min(2, len(people))

    margin = _CONTEXT_MS
    while len(people) > 1 and margin < _MOST_CONTEXT_MS and missing(start_ms - margin, end_ms + margin):
        margin += _CONTEXT_MS
    return max(0, start_ms - margin), min(whole_ms, end_ms + margin)


def other_voice(own: np.ndarray, other: np.ndarray, words: list[Word]) -> np.ndarray:
    """Frames of one microphone that the other one explains: it is much louder, or its words are there and this one is not
    itself much louder."""
    wide = np.ones(11) / 11  # a third of a second, so that single frames do not decide
    difference = np.convolve(other - own, wide, mode="same")
    has_words = np.zeros(len(own) + 1, dtype=np.int32)
    for word in words:
        has_words[min(len(own), max(0, word.start_ms - 300) // FRAME_MS)] += 1
        has_words[min(len(own), (word.end_ms + 300) // FRAME_MS + 1)] -= 1
    return (difference >= _LOUDER_DB) | ((np.cumsum(has_words[:-1]) > 0) & (difference > -_LOUDER_DB))


def _pitch_moves(sound: np.ndarray) -> bool | None:
    """Whether 20 seconds of sound hold a voice whose pitch glides, as it does in speech. Notes and ringing keep theirs.
    None when too little of it has a pitch to tell."""
    size, hop, transform = 640, 160, 2048
    low, high = RATE // 400, RATE // 70
    count = (len(sound) - size) // hop
    if count < 20:
        return None
    frames = np.lib.stride_tricks.sliding_window_view(sound, size)[: count * hop : hop].astype(np.float32)
    window = np.hanning(size).astype(np.float32)
    loud = np.sqrt((frames**2).mean(axis=1))
    frames = (frames - frames.mean(axis=1, keepdims=True)) * window
    alike = np.fft.irfft(np.abs(np.fft.rfft(frames, transform, axis=1)) ** 2, axis=1)
    shape = np.fft.irfft(np.abs(np.fft.rfft(window, transform)) ** 2)
    alike = (alike / (alike[:, :1] + 1e-9) / (shape / shape[0] + 1e-9))[:, low : high + 1]
    every = np.arange(count)
    # The shortest lag that is nearly as good as the best, so that the voice is not taken an octave too low.
    lag = (alike >= 0.9 * alike.max(axis=1, keepdims=True)).argmax(axis=1)
    for _ in range(20):
        further = np.minimum(lag + 1, alike.shape[1] - 1)
        lag = np.where(alike[every, further] > alike[every, lag], further, lag)
    voiced = (alike[every, lag] > 0.6) & (loud > np.percentile(loud, 95) * 10 ** (-25 / 20))
    lag = np.clip(lag, 1, alike.shape[1] - 2)
    a, b, c = alike[every, lag - 1], alike[every, lag], alike[every, lag + 1]
    tone = 12 * np.log2(RATE / (lag + low + np.clip(0.5 * (a - c) / (a - 2 * b + c - 1e-9), -0.5, 0.5)))
    smooth = np.concatenate([[False], voiced[1:] & voiced[:-1] & (np.abs(np.diff(tone)) < 1.5), [False]])
    edges = np.flatnonzero(smooth[1:] != smooth[:-1])
    steps, long = [], 0
    for first, last in zip(edges[::2], edges[1::2], strict=True):
        if last - first >= 10:  # 100 ms of one voice
            even = np.convolve(tone[first : last + 1], np.ones(5) / 5, mode="valid")
            steps.append(np.abs(even[5:] - even[:-5]))
            long += last - first
    if long < 0.06 * count:
        return None
    return float((np.concatenate(steps) > 0.3).mean()) >= 0.45


def like_a_voice(sound: np.ndarray, start_ms: int, end_ms: int) -> bool:
    """False only when the stretch clearly has steady tones, like music or ringing, and no part with the pitch of speech."""
    part = 20 * RATE
    first, last = start_ms * RATE // 1000, end_ms * RATE // 1000
    steady = seen = 0
    step = part // 2 if last - first <= 600 * RATE else part
    for at in range(first, max(first + 1, last - part // 2), step):
        moves = _pitch_moves(np.asarray(sound[at : min(last, at + part)]))
        if moves:
            return True
        seen += 1
        steady += moves is False
    return steady * 2 < seen or not seen


def _anchors(old: list[Word], new: list[Word]) -> list[tuple[int, int]]:
    """The same word at nearly the same time in both lists, as many as possible in one order."""
    where: dict[str, list[int]] = {}
    for j, text in enumerate(by_word(w.text for w in new)):
        where.setdefault(text, []).append(j)
    ends: list[int] = []  # for each length, the smallest last place in the new list
    last: list[tuple[int, int]] = []
    back: dict[tuple[int, int], tuple[int, int] | None] = {}
    for i, (word, text) in enumerate(zip(old, by_word(w.text for w in old), strict=True)):
        for j in reversed(where.get(text, []) if text else []):
            slack = _NEAR_MS if word.utterance is None and new[j].utterance is None else _NEAR_ROUGH_MS
            if abs(word.middle - new[j].middle) > slack:
                continue
            at = bisect_right(ends, j - 1)
            back[(i, j)] = last[at - 1] if at else None
            if at == len(ends):
                ends.append(j)
                last.append((i, j))
            else:
                ends[at], last[at] = j, (i, j)
    out = []
    here = last[-1] if last else None
    while here:
        out.append(here)
        here = back[here]
    return out[::-1]


def _take_time(word: Word, better: Word) -> None:
    word.start_ms, word.end_ms, word.guessed = better.start_ms, better.end_ms, better.guessed
    word.utterance, word.utterance_start, word.utterance_end = better.utterance, better.utterance_start, better.utterance_end


def _pairs(old: list[Word], new: list[Word], sent: tuple[int, int]) -> tuple[list[tuple[int, int]], dict[int, float]]:
    """Which held word is which new one, and by how much the time of a held word was wrong.

    First come the words that both lists have at one time. Between them, a held word that the new answer does not hear at its
    time, but in the same order at another, had a wrong time. One or two words are not enough to say so: people repeat them.
    """
    near = _anchors(old, new)
    pairs: list[tuple[int, int]] = []
    wrong: dict[int, float] = {}
    for (p1, q1), (p2, q2) in zip([(-1, -1), *near], [*near, (len(old), len(new))], strict=True):
        if p1 >= 0:
            pairs.append((p1, q1))
        known: float | None = None
        mine, theirs = by_word(w.text for w in old[p1 + 1 : p2]), by_word(w.text for w in new[q1 + 1 : q2])
        for a, b, size in SequenceMatcher(None, mine, theirs, autojunk=False).get_matching_blocks():
            if size < _ALIKE:
                continue
            some = [(p1 + 1 + a + k, q1 + 1 + b + k) for k in range(size)]
            apart = [new[q].middle - old[p].middle for p, q in some]
            # The new answer must cover the time at which the words are held, or it cannot say that they are not there.
            proven = any(sent[0] <= old[p].middle <= sent[1] for p, _ in some)
            if proven or (known is not None and abs(apart[0] - known) <= _NEAR_MS):
                pairs += some
                wrong.update((p, off) for (p, _), off in zip(some, apart, strict=True))
                known = apart[-1]
    return pairs, wrong


def place(
    held: list[Word],
    found: list[Word],
    hole: tuple[int, int],
    sent: tuple[int, int],
    doubts: list[int],
    name: Callable[[str], str],
) -> list[Word]:
    """The words held already, together with those of a second request for a stretch without words.

    Words that are held are not repeated; where their time was wrong they move to the better one. Only what is left is new. It is
    inserted and says that it came from a second request. Where it cannot be told whether it is new, both stay and the time is
    added to `doubts`.
    """
    by_time = sorted(range(len(held)), key=lambda i: _by_time(held[i]))
    reach = hole[1] - hole[0] + _EDGE_MS
    order = [i for i in by_time if held[i].end_ms >= sent[0] - reach and held[i].start_ms <= sent[1] + reach]
    old, new = [held[i] for i in order], sorted(found, key=_by_time)
    # The stretch was cut to what sounds like speech. Without words it is up to the next word on both sides.
    hole = (
        max([sent[0], *(w.end_ms for w in old if w.middle <= hole[0])]),
        min([sent[1], *(w.start_ms for w in old if w.middle >= hole[1])]),
    )
    pairs, wrong = _pairs(old, new, sent)
    names = _label_map(old, new, pairs)
    known = any(w.speaker for w in held)
    inner = lambda w: sent[0] + _EDGE_MS < w.middle < sent[1] - _EDGE_MS  # noqa: E731  # the first and last word may be cut
    if not pairs and sum(map(inner, old)) >= _ALIKE and sum(map(inner, new)) >= _ALIKE:
        doubts.append(hole[0])  # nothing in common, though both have words around the stretch
    # Where the clock stood still, only the first words are still near the right time.
    stood = {
        p for p in range(len(old)) if any(old[p].start_ms == w.start_ms for w in old[max(0, p - 1) : p] + old[p + 1 : p + 2])
    }
    for p, q in pairs:
        if p in wrong or p in stood or (old[p].guessed and not new[q].guessed):
            _take_time(old[p], new[q])
    if pairs and pairs[-1][0] in wrong:
        # The clock was off up to the last word that both have, so what the same answer says after it is off as well.
        last, shift = old[pairs[-1][0]], round(wrong[pairs[-1][0]])
        for i in by_time[by_time.index(order[pairs[-1][0]]) + 1 :]:
            word = held[i]
            if word.call == last.call and word.utterance is None:
                word.start_ms = max(last.start_ms, word.start_ms + shift)
                word.end_ms, word.guessed = max(word.start_ms, word.end_ms + shift), True

    paired_old, paired_new = {p for p, _ in pairs}, {q for _, q in pairs}
    before: dict[int, list[Word]] = {}  # new words that go before this place of `held`
    borders = [(-1, -1), *pairs, (len(old), len(new))]
    for (p1, q1), (p2, q2) in itertools.pairwise(borders):
        left = [old[p] for p in range(p1 + 1, p2) if p not in paired_old]
        fresh = [new[q] for q in range(q1 + 1, q2) if q not in paired_new]
        if p1 >= 0 and p2 < len(old) and (p1 in wrong or p2 in wrong):
            # Words between others that moved go with them, though nobody heard where exactly they are.
            low, high = old[p1].start_ms, max(old[p1].start_ms, old[p2].start_ms)
            for word in left:
                start = min(max(word.start_ms, low), high)
                word.guessed = word.guessed or start != word.start_ms
                word.start_ms, word.end_ms = start, min(max(word.end_ms, start), high)
        come = [w for w in fresh if hole[0] - _EDGE_MS / 2 <= w.middle <= hole[1] + _EDGE_MS / 2]
        rest = [w for w in fresh if w not in come and inner(w)]
        rivals = [w for w in left if any(abs(w.middle - r.middle) <= _NEAR_MS for r in rest)]
        for word in rivals:  # another hearing of words that are held
            word.differs = True
        if len(rest) >= len(rivals) + _ALIKE:
            doubts.append(rest[0].start_ms)
            come = sorted([*come, *rest], key=_by_time)
        elif not rivals:
            for word in rest:
                word.differs = True
            come = sorted([*come, *rest], key=_by_time)
        texts = {normal(w.text) for w in come}
        if any(normal(w.text) in texts for w in left if w not in rivals and sent[0] <= w.middle <= sent[1]):
            doubts.append(come[0].start_ms)
        for word in come:
            after = next((p for p in range(p1 + 1, p2) if old[p].start_ms > word.start_ms), p2)
            if after < len(old):
                spot = order[after]
            elif old:
                spot = order[-1] + 1
            else:
                spot = next((i for i in by_time if held[i].start_ms > word.start_ms), len(held))
            before.setdefault(spot, []).append(word)
            word.second_request = True
    labels: dict[str, str] = {}
    for word in (w for some in before.values() for w in some):
        if word.speaker is not None:
            if word.speaker not in names and word.speaker not in labels:
                labels[word.speaker] = name(word.speaker) if known else word.speaker
            word.unsafe_speaker = known and word.speaker not in names
            word.speaker = names.get(word.speaker) or labels[word.speaker]
    for spot, some in before.items():
        make_room(held, spot, some)
    out: list[Word] = []
    for i, word in enumerate(held):
        out += [*before.get(i, []), word]
    return out + before.get(len(held), [])
