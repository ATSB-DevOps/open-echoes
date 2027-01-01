# Echoes: notes for the pilot

Echoes helps people write a statement. It does not replace them. Every sentence is checked by the officer, read back to the witness and signed by hand.
Until the pilot has been decided, use only invented material or recordings that everyone in them has agreed to.

## Before the first recording

| What | Why |
|---|---|
| Use a paid Google key and record in writing that speech and text go to Google | Google may use content from free keys to improve its products |
| Leave AI limited to material up to "Internal" | It is the default. Raising it is a decision for the department, with a reason |
| Copy `audit-heads` (without Docker: `/var/lib/echoes-heads`) every day to a place no Echoes administrator controls, or set `AUDIT_HEADS_TO` | A copy kept outside proves each log up to the entry number that the file gives for it, even against someone who controls the server. What was written after that, also while the copy was being made, is covered by the next copy, so copy often |
| Keep `secrets/master_key` (without Docker: `ECHOES_MASTER_KEY` in `/etc/echoes/echoes.env`) apart from the backups, and try a restore once on another machine | Without the key nobody can read the data. Work done after the last backup is lost in a restore |
| Set up the daily backup with a copy on another machine (operations guide, "Backups by themselves") | Echoes only raises an alert when there is none. It cannot make one by itself |
| Behind a tunnel, set `ECHOES_TUNNEL_FROM` to the private address of the machine that runs the tunnel, and `ECHOES_CLIENT_IP_HEADER` with it ([operations guide, "Behind Cloudflare Tunnel"](OPERATIONS.md#behind-cloudflare-tunnel)) | Otherwise every visitor seems to come from one address |
| With Authentik, only administrators may enter or change e-mail addresses. Leave `OIDC_LINK_BY_EMAIL` off | The supplied Authentik set-up reports every address as confirmed, and Echoes relies on that |
| Give each department two administrators, and agree who locks and who sends back | Whoever locks a statement should not be the one who sends it back |
| Let a legal officer check the Section 90A sheet and the wording for witnesses, and a native speaker the Malay | Software cannot decide either |
| Try every phone and laptop model you will use: an incoming call, the screen going dark, the device asleep, no network | This was only tested with simulated devices |

## In the interview

1. Record on a device that is charged, with nothing else running. Keep the page open until the recording is stopped **and sent**. Nothing is on the server before that.
2. Look at the page now and then. If it reports an interruption or a muted microphone, say so aloud and repeat the question.
   A busy computer can lose sound in many pieces too short to notice. The page speaks up once about 1.5 seconds are missing in all (in long recordings a third of a second more for each hour). **Less than that is lost without any warning.**
   The place that it names is where it noticed. What is missing can be spread over the time before that, so listen to the whole stretch.
3. Use a second recorder in the first weeks.
4. If the page says that the device is full or cannot store, stop the recording first. Do not load the page again: what was not stored would be lost.
5. If the page is blank or shows an error, load it again. What was stored until then is offered for sending; the last second or two can be missing.
   It cannot be continued in the same file, so start a second recording for the rest of the interview and say aloud that you do.
6. Until a recording is sent, do not clear the browser's data and do not use a private window.

## Checking

- Open **Pictures** on a document, saved page or photograph. Select the image to enlarge it. Follow its place to the text if there is a matching passage. Compare the AI description with the image itself. Confirm it, correct it or reject it with a reason. Do not infer identity or cause from appearance.
- Expand **Other pictures** to see skips and failures. **Describe this picture** asks about one picture and preserves all other reviews. Scans with enough text and pictures past the limit have no preview until you request one. Echoes opens the original again and keeps the copy it makes.
- **Description history** shows the machine wording first and each review with its author, time and reason. **Describe pictures** starts a fresh set. When there are reviews, check the number in the confirmation before going ahead. The previous reviews stay with the previous set.
- A photograph with no words can have an empty transcript. Inspect the original before acknowledging the warning. Certifying the text leaves the pictures outside the certificate. Check the unreviewed count in the dialog. It tells you if descriptions have never run, are in progress or cannot be loaded. You can still certify.

- Compare **every** sentence of a drafted statement with the recording before the read-back, not just the marked ones. Marks show where the machine is unsure. A place without a mark can still be wrong.
- Look closely at names, amounts, dates, and words like "not" and "never".
- "Speaker not known": listen and decide who spoke. A sentence in other words than the recording can lose this mark.
- Every document and picture carries the sentence that ticks, circles, strikes and colours can carry meaning, and the question at Certify says it again. It is a general reminder and does not mean that Echoes found something. Look through the original once for such marks.
- A warning, or a note at a passage, that names a place and asks you to compare it with the original is something else: Echoes saw something on that page, sheet or paragraph whose meaning only shows in the look of it, such as a drawn box, a tick, a ring, a line through words, or a cell that Excel colours or strikes out by a rule. Or it found words that nobody can see there, because something covers them or their colour is that of the paper; they are listed as hidden text and are not part of the sentence. Echoes knows a short list of plain looks and names all others, also harmless ones: nearly every saved web page gets this warning, and so does every page with a drawn logo, a form or a frame with round corners, and every cell whose number format adds words of its own. Expect it, and tell the officers why. It does not say what it means, because a guess could turn a "no" into a "yes". It does not mean that something is wrong. Open the original at the place that is named, read there what was ticked, crossed out or hidden, and correct the text if it says something else. Do this before you rely on the document or acknowledge the warning.
- "Only in the copier text" in a scanned document: look at the original page. That text comes from the scanner and may not match what is printed.
- Under **More choices** when adding files, select up to eight languages in **Also translate into**. Open **Other** (**Lain-lain**) for more. Clear a tick to remove a choice. In the Translation tab, use **Into** for one language. Existing Cantonese translations remain readable. Use **Languages spoken** separately for what you expect to hear.
- Echoes was tested most with Malay, English, Mandarin and Tamil. Have a speaker of this language check the translation. Compare dates, amounts, names and any lines with a warning against the original.
- A translation helps people understand. The original recording decides.

## Signing and locking

- Hand the device over with the button for it. The witness and the interpreter sign only then. Echoes records that the page was switched to the witness's view and by whom. It cannot prove that the device changed hands or who held the pen, so note who was present.
- If an interpreter took part, the interpreter signs too.
- Whoever locks should know who was in the room, and reads the notice before the lock instead of just ticking it.
- "Lock check failed" on a statement: do not use it. Call the administrator.

## Handing evidence over

- In a pack, look for pictures.pdf, pictures.json and the clean images in pictures/. Only confirmed and corrected descriptions are printed. The machine wording accompanies corrections. Check whether another run was in progress. Make a new pack after reviewing later results.

- Give the recipient the evidence pack. Tell them **another way**, for example by phone or letter, two things: the address that you type for Echoes, with its port if it has one, and `/verify/` behind it (`https://<your Echoes>:8443/verify/`), and the fingerprint of your Echoes key.
- The recipient types that address, takes `VERIFY.html` or `verify.py` **from there**, and checks that the page shows the same fingerprint. Nobody has to sign in, and the page says nothing about cases.
- The recipient opens that `VERIFY.html`, or runs `python3 -I verify.py <pack> <fingerprint>`. The checker inside the pack is only for convenience: whoever forges a pack can forge it as well, so its result alone proves nothing.
- If the recipient cannot reach your Echoes, hand over the checker on another way than the pack, and its SHA-256 by phone or letter.

| Exit code | Meaning |
|---|---|
| 0 | Confirmed: unchanged, signed by this Echoes, and every kind of record in it was held against the audit log |
| 1 | Not to be relied on, for one of three reasons that the verdict names: the pack was changed or damaged; or the audit log behind it failed its check; or its records contradict the audit log |
| 2 | Files unchanged, but the signer was not confirmed because no fingerprint was given |
| 3 | Not signed by this Echoes |
| 4 | Genuine, but not fully checked: unchanged and signed by this Echoes, and nothing speaks against it, but the audit log does not say enough about some of its records. The line NOT CHECKED names them. Expected for items and packs made by an earlier version of Echoes |

- Read the whole verdict, not only the number. With 2 there can be a line NOT CHECKED too. With the second and third reason for 1 the pack itself is as Echoes made it: do not send for a new copy, call the security team of the organisation that gave it.
- A pack with 4 is not a bad pack. Say so to the recipient beforehand, and what was not checked.

## What nobody should promise

- That a transcript, a translation or a draft is free of errors. Accuracy with real Malaysian speech has not been measured yet.
- That a court will accept a statement or a pack. Echoes supplies facts for the court, not the decision.
- That no material leaves the building. With Google models it goes to Google.
- That Echoes recognises voices or proves who spoke.
- That a recording has no gaps. The report about interruptions comes from the device itself.

## Known limits

- A recording that was not sent yet exists only in the browser that made it, and can only be sent from there. Very old browsers cannot record at all.
- After several wrong passwords from elsewhere, a person can wait up to 15 minutes on a new device. A person gets at most six sign-in codes by e-mail in an hour; with an authenticator app this limit does not apply.
- After loading a page again, an invitation or password link must be opened again from where you received it: the e-mail, or the message of the administrator who gave it to you. If you cannot find it, ask that administrator for a new one.
- A few server messages appear in English in the Malay view.
- Audit logs far above one million entries for one department make signing slower. This will not matter in a pilot.

## What to measure

Take ten recordings that a person has written down word for word, in each language you need, with at least one interpreted and one noisy interview. Count wrong names, numbers and negations
separately, and note which of them Echoes had marked. Measure the officer's time with and without Echoes. Decide before the pilot which result is good enough, and who may stop it.

## Names and numbers in text

Text masking is on by default. Before asking for a translation, summary, facts or a statement draft, Echoes replaces detected names, MyKad and passport numbers, phone numbers, email addresses, accounts, cards and number plates with codes. It puts the spellings back here. The source and stored transcript stay unchanged. Organisations, places, dates, times and amounts normally remain visible.

**Sound, scans and pictures go to the model without masking.** Vocabulary accompanying sound can contain names. For sensitive cases use the classification limit to prevent those calls. The private finder needs 4 GB of memory. A failure makes protected work wait.

On our own test set, the finder marked names with exact boundaries in 30 of 30 Malay lines, 30 of 30 English lines, 28 of 30 Chinese lines, 29 of 30 Tamil lines and 30 of 30 mixed-language lines. It changed 2 of 200 ordinary lines that contained nothing private. All 200 separate MyKad, phone, email and card examples matched. Real recordings are harder.

Open **Details** and **What the AI sees**. Review the list, type a missed name under **Mask this too**, then check the preview. This cannot recall text already sent. Review any translation too before making a redacted copy. Check the finished copy for missed names and clues to identity before sharing it. It is not the original record.
