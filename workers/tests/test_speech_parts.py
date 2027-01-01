"""Chunking, joining, comparing and segmenting, each on its own."""

from __future__ import annotations

import numpy as np

from echoes_worker.speech import chunks, compare, segments
from echoes_worker.speech.chunks import MAX_MS, OVERLAP_MS, Chunk
from echoes_worker.speech.merge import Speakers, join_chunk
from echoes_worker.speech.words import Word, from_answer, join, language_code, units

FRAMES_PER_MIN = 2000


def loudness(minutes: float, pauses: list[float]) -> np.ndarray:
    db = np.full(int(minutes * FRAMES_PER_MIN), -20.0, dtype=np.float32)
    for at in pauses:
        middle = int(at * FRAMES_PER_MIN)
        db[middle - 20 : middle + 20] = -80
    return db


def test_short_recording_is_one_chunk():
    assert chunks.plan(loudness(9, [4]), 9 * 60_000) == [Chunk(0, 0, 540_000, 0)]


def test_cuts_fall_in_pauses_near_eight_minutes_with_overlap():
    plan = chunks.plan(loudness(30, [3, 7.5, 9.8, 15.2, 23]), 30 * 60_000)
    assert [round(c.end_ms / 60_000, 1) for c in plan] == [7.5, 15.2, 23.0, 30.0]
    for before, after in zip(plan, plan[1:], strict=False):
        assert after.cut_ms == before.end_ms
        assert after.start_ms == before.end_ms - OVERLAP_MS


def test_no_chunk_is_longer_than_twelve_minutes_without_any_pause():
    db = np.random.default_rng(0).normal(-20, 1, 100 * FRAMES_PER_MIN).astype(np.float32)
    plan = chunks.plan(db, 100 * 60_000)
    assert max(c.end_ms - c.start_ms for c in plan) <= MAX_MS
    assert plan[0].start_ms == 0 and plan[-1].end_ms == 100 * 60_000
    assert all(b.start_ms < a.end_ms for a, b in zip(plan, plan[1:], strict=False))


def spoken(text: str, start: int, speaker: str | None = "spk:0", step: int = 400) -> list[Word]:
    return [Word(w, start + n * step, start + n * step + 300, speaker) for n, w in enumerate(text.split())]


CHUNK = Chunk(1, 465_000, 900_000, 480_000)


def first_chunk(speakers: Speakers, *turns: tuple[str, int, str]) -> list[Word]:
    words = [w for text, start, who in turns for w in spoken(text, start, who)]
    return join_chunk([], words, Chunk(0, 0, 480_000, 0), speakers)


def test_overlap_is_heard_twice_but_kept_once():
    speakers = Speakers()
    done = first_chunk(speakers, ("one two three four five six seven", 470_000, "spk:0"))
    fresh = spoken("one two three four five six seven", 470_120, "spk:0") + spoken("eight nine", 481_000, "spk:0")
    out = join_chunk(done, fresh, CHUNK, speakers)
    assert [w.text for w in out] == ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine"]
    assert {w.speaker for w in out} == {"Speaker 1"}


def test_repeated_words_in_the_overlap_do_not_confuse_the_splice():
    speakers = Speakers()
    done = first_chunk(speakers, ("no no no it was no not me no", 471_000, "spk:0"))
    fresh = spoken("no no no it was no not me no", 471_050) + spoken("no no", 482_000)
    assert [w.text for w in join_chunk(done, fresh, CHUNK, speakers)] == [
        "no",
        "no",
        "no",
        "it",
        "was",
        "no",
        "not",
        "me",
        "no",
        "no",
        "no",
    ]


def test_a_word_only_the_new_chunk_heard_at_the_cut_is_not_lost():
    speakers = Speakers()
    done = first_chunk(speakers, ("a b c d", 472_000, "spk:0"))
    fresh = spoken("a b c d", 472_000) + spoken("late", 479_600) + spoken("next", 480_500)
    assert [w.text for w in join_chunk(done, fresh, CHUNK, speakers)] == ["a", "b", "c", "d", "late", "next"]


def test_speakers_are_joined_when_the_overlap_settles_it():
    speakers = Speakers()
    done = first_chunk(speakers, ("saya tidak tahu tentang itu", 468_000, "spk:0"), ("betul kah begitu tuan", 473_000, "spk:1"))
    # The second chunk numbers the same people the other way round.
    fresh = spoken("saya tidak tahu tentang itu", 468_000, "spk:1") + spoken("betul kah begitu tuan", 473_000, "spk:0")
    fresh += spoken("ya", 481_000, "spk:1") + spoken("terima kasih", 483_000, "spk:0")
    out = join_chunk(done, fresh, CHUNK, speakers)
    assert [(w.text, w.speaker) for w in out[-3:]] == [("ya", "Speaker 1"), ("terima", "Speaker 2"), ("kasih", "Speaker 2")]
    assert not any(w.unsafe_speaker for w in out)


def test_a_speaker_silent_in_the_overlap_gets_a_new_flagged_label():
    speakers = Speakers()
    done = first_chunk(speakers, ("early words here", 1_000, "spk:0"), ("saya tidak tahu tentang itu", 470_000, "spk:1"))
    fresh = spoken("saya tidak tahu tentang itu", 470_000, "spk:0") + spoken("siapa saya", 482_000, "spk:1")
    out = join_chunk(done, fresh, CHUNK, speakers)
    assert out[-1].speaker == "Speaker 3" and out[-1].unsafe_speaker
    built = segments.build(out, np.full(20_000, -20.0))
    assert built[-1]["flags"] == ["new_speaker_label"]
    assert built[0]["flags"] == []


def test_two_words_are_not_enough_to_join_and_mixed_votes_are_not_trusted():
    speakers = Speakers()
    done = first_chunk(speakers, ("ya betul", 474_000, "spk:0"))
    out = join_chunk(done, spoken("ya betul", 474_000) + spoken("jadi", 481_000), CHUNK, speakers)
    assert out[-1].speaker == "Speaker 2" and out[-1].unsafe_speaker

    speakers = Speakers()
    done = first_chunk(speakers, ("a b c d", 470_000, "spk:0"), ("e f g h", 473_000, "spk:1"))
    fresh = spoken("a b c d", 470_000, "spk:0") + spoken("e f g h", 473_000, "spk:0") + spoken("z", 481_000, "spk:0")
    out = join_chunk(done, fresh, CHUNK, speakers)  # one label for two known people: never guess
    assert out[-1].speaker == "Speaker 3" and out[-1].unsafe_speaker


def test_disagreement_marks_only_the_words_that_differ():
    primary = spoken("Saya terima wang RM5,000 daripada Encik Ali.", 0)
    assert compare.mark(primary, spoken("saya terima wang rm5000 dari encik ali", 0)) == 1
    assert [w.text for w in primary if w.differs] == ["daripada"]


def test_disagreement_when_the_second_model_heard_more():
    primary = spoken("saya bayar", 0)
    compare.mark(primary, spoken("saya tidak bayar", 0))
    assert [w.differs for w in primary] == [False, True] and primary[1].reading.said == ["tidak", "bayar"]


def test_chinese_is_compared_by_character_whatever_the_word_split():
    assert units("我在 吉隆坡，工作。") == list("我在吉隆坡工作")
    primary = [Word("我在", 0, 1), Word("吉隆坡", 1, 2), Word("工作", 2, 3)]
    assert compare.mark(primary, [Word("我", 0, 1), Word("在吉隆坡", 1, 2), Word("上班", 2, 3)]) == 1
    assert primary[2].differs


def test_segments_break_on_speaker_pause_and_limits():
    words = spoken("a b", 0, "A") + spoken("c", 800, "B") + spoken("d", 2_400, "B") + spoken("e", 4_000, "B")
    assert [[w.text for w in g] for g in segments.group(words)] == [["a", "b"], ["c"], ["d"], ["e"]]
    long = segments.group(spoken(" ".join(["x"] * 200), 0, "A", step=310))
    assert max(len(g) for g in long) <= 60
    slow = segments.group(spoken(" ".join(["x"] * 60), 0, "A", step=1400))
    assert all(g[-1].end_ms - g[0].start_ms <= 30_000 for g in slow)
    assert sum(len(g) for g in slow) == 60


def test_utterance_times_are_flagged_and_never_shown_as_word_times():
    answer = {
        "model_call_id": "c1",
        "timing": "segment",
        "words": [{"text": "நான் வேலை செய்கிறேன்", "start_ms": 1000, "end_ms": 4000, "speaker": "S1", "language": "ta-IN"}],
    }
    built = segments.build(from_answer(answer, 60_000, 10_000), np.full(5_000, -20.0))
    assert built[0]["flags"] == ["no_timing"]
    assert built[0]["text"] == "நான் வேலை செய்கிறேன்"
    assert built[0]["language"] == "ta"
    assert {(w["s"], w["e"]) for w in built[0]["words"]} == {(61_000, 64_000)}


def test_text_joining_and_language_codes():
    assert join(["我", "在", "KL", "工作"]) == "我在 KL 工作"
    assert join(["Saya", "kerja", "."]) == "Saya kerja ."
    assert [language_code(c) for c in ("cmn-Hans-CN", "ms-MY", "en-US", None)] == ["zh", "ms", "en", None]


def test_model_times_outside_the_chunk_are_pulled_in():
    answer = {"words": [{"text": "a", "start_ms": -5, "end_ms": 10}, {"text": "b", "start_ms": 9_000, "end_ms": 99_000}]}
    assert [(w.start_ms, w.end_ms) for w in from_answer(answer, 0, 10_000)] == [(0, 10), (9_000, 10_000)]
