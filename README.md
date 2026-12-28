# juicer-skipper

A browser extension that automatically skips a YouTube video every time xQc talks.

> **Status: planning.** There is no working extension here yet. Everything below describes the intended design.

## How it will work

1. **Enroll a voice.** Mark a stretch of a video where xQc is talking. The extension saves a voiceprint in your browser.
2. **Watch.** The extension listens to the video's audio and compares each voice it hears with the saved one.
3. **Skip.** When the voice matches, the video moves ahead until someone else is talking.

No voiceprint will ship with the extension. You enroll the voice yourself, so it can work for any speaker.

## Goals

- Recognise voices on your device, without sending audio anywhere
- Request access to YouTube only
- Offer both jumping ahead and muted fast-forward
- Support Chrome first, then Firefox

## Expected limitations

- The extension has to hear a voice before it can recognise it, so the start of each remark may still play.
- Very short remarks may get through.
- Talking over the original video will be harder to detect than talking while it is paused.
- Similar voices may cause false skips.

## Roadmap

- [ ] Chrome prototype: capture audio and detect speech
- [ ] Voice enrollment and matching
- [ ] Skip and fast-forward controls
- [ ] Firefox audio capture (Firefox has no `tabCapture` API)
- [ ] Chrome Web Store and Firefox Add-ons releases

## Disclaimer

This is an unofficial project. It is not affiliated with or endorsed by xQc, YouTube or Google.

## License

[MIT](LICENSE)
