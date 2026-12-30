//! Apple's Speech framework and the two questions, by hand: eight classes, twenty-five calls. The frameworks are opened at
//! the first press, by their full path inside macOS.
//!
//! The words are understood on this Mac or not at all: [`Speech::begin`] gives up if macOS cannot do that, and says so in
//! the request as well. It never fetches a language.
use crate::{
    Why,
    session::{Allowed, Hearing, Question},
};
use block2::{Block, RcBlock};
use objc2::{
    ffi::NSInteger,
    msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, Bool, NSObject},
};
use objc2_foundation::{NSArray, NSError, NSLocale, NSOperationQueue, NSString, ns_string};
use std::{
    ffi::CStr,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering::*},
        mpsc::{Receiver, Sender, channel},
    },
    thread::sleep,
    time::Duration,
};

const AVFOUNDATION: &CStr = c"/System/Library/Frameworks/AVFoundation.framework/AVFoundation";
const SPEECH: &CStr = c"/System/Library/Frameworks/Speech.framework/Speech";
/// `SFSpeechRecognitionTaskHintUnspecified`. With "dictation", developers report, macOS refuses while the Mac's own Dictation
/// is off (developer.apple.com/forums/thread/691271).
const ANY_KIND: NSInteger = 0;
/// A recognizer that has just been made may need a moment before it says that it can do without a server.
const TRIES: (u32, Duration) = (20, Duration::from_millis(50));

type OnMicrophone = dyn Fn(Bool);
type OnSpeech = dyn Fn(NSInteger);
type OnWords = dyn Fn(*mut NSObject, *mut NSError);

pub(super) struct Classes {
    device: &'static AnyClass,
    recognizer: &'static AnyClass,
    request: &'static AnyClass,
    pub(super) format: &'static AnyClass,
    pub(super) buffer: &'static AnyClass,
    /// `AVMediaTypeAudio`
    audio: Retained<NSString>,
}
impl Classes {
    /// Loading them asks nobody and opens nothing.
    pub(super) fn load() -> Option<Self> {
        let open = |path: &CStr| {
            // SAFETY: a framework of macOS by its full path.
            let it = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            (!it.is_null()).then_some(it)
        };
        let av = open(AVFOUNDATION)?;
        open(SPEECH)?;
        // SAFETY: a constant of that framework: the address of a pointer to a string that stays for ever.
        let audio = unsafe {
            let at: *const *mut NSString = libc::dlsym(av, c"AVMediaTypeAudio".as_ptr()).cast();
            Retained::retain(*at.as_ref()?)?
        };
        Some(Self {
            device: AnyClass::get(c"AVCaptureDevice")?,
            recognizer: AnyClass::get(c"SFSpeechRecognizer")?,
            request: AnyClass::get(c"SFSpeechAudioBufferRecognitionRequest")?,
            format: AnyClass::get(c"AVAudioFormat")?,
            buffer: AnyClass::get(c"AVAudioPCMBuffer")?,
            audio,
        })
    }
}

/// 0: not asked. The answer comes in on a thread of macOS. What macOS says itself goes before it.
#[derive(Clone, Default)]
struct Answer(Arc<AtomicU8>);
impl Answer {
    const WAITING: u8 = 1;
    const YES: u8 = 2;
    const NO: u8 = 3;
    fn set(&self, yes: bool) {
        self.0
            .store(if yes { Self::YES } else { Self::NO }, Release);
    }
}

pub(super) struct Speech {
    classes: Classes,
    microphone: Answer,
    speech: Answer,
    /// Kept for the next press, which is then quicker.
    recognizer: Option<Retained<NSObject>>,
    request: Option<Retained<NSObject>>,
    task: Option<Retained<NSObject>>,
    /// Of this press only: whatever comes from an earlier one goes to a receiver that is no more.
    words: Option<Receiver<Hearing>>,
}
impl Speech {
    pub fn load() -> Option<Self> {
        Some(Self {
            classes: Classes::load()?,
            microphone: Answer::default(),
            speech: Answer::default(),
            recognizer: None,
            request: None,
            task: None,
            words: None,
        })
    }
    /// Never asks. The sentences in Info.plist have been looked for.
    pub fn allowed(&self, question: Question) -> Allowed {
        let c = &self.classes;
        let (answer, status): (_, NSInteger) = match question {
            Question::Microphone => (&self.microphone, unsafe {
                // SAFETY: the header's signature, with AVFoundation's own constant.
                msg_send![c.device, authorizationStatusForMediaType: &*c.audio]
            }),
            // SAFETY: the header's signature.
            Question::Speech => (&self.speech, unsafe {
                msg_send![c.recognizer, authorizationStatus]
            }),
        };
        match (status, answer.0.load(Acquire)) {
            (3, _) | (0, Answer::YES) => Allowed::Yes,
            (0, Answer::WAITING) => Allowed::Waiting,
            (0, 0) => Allowed::NotAsked,
            // Both have "denied" and "restricted" here, in different order.
            _ => Allowed::No,
        }
    }
    /// The only two calls that make macOS ask.
    pub fn ask(&mut self, question: Question) {
        let c = &self.classes;
        match question {
            Question::Microphone => {
                let answer = self.microphone.clone();
                answer.0.store(Answer::WAITING, Release);
                let done = RcBlock::new(move |yes: Bool| answer.set(yes.as_bool()));
                let done: &Block<OnMicrophone> = &done;
                // SAFETY: the header's signature; the sentence is there.
                let (): () = unsafe {
                    msg_send![c.device, requestAccessForMediaType: &*c.audio, completionHandler: done]
                };
            }
            Question::Speech => {
                let answer = self.speech.clone();
                answer.0.store(Answer::WAITING, Release);
                let done = RcBlock::new(move |status: NSInteger| answer.set(status == 3));
                let done: &Block<OnSpeech> = &done;
                // SAFETY: the same.
                let (): () = unsafe { msg_send![c.recognizer, requestAuthorization: done] };
            }
        }
    }

    /// The one for American English, if it can do without a server.
    fn recognizer(&mut self) -> Result<Retained<NSObject>, Why> {
        let able = |r: &NSObject| {
            // SAFETY: two properties of `SFSpeechRecognizer`.
            let on_this_mac: Bool = unsafe { msg_send![r, supportsOnDeviceRecognition] };
            // SAFETY: the same.
            let ready: Bool = unsafe { msg_send![r, isAvailable] };
            on_this_mac.as_bool() && ready.as_bool()
        };
        if let Some(r) = self.recognizer.take_if(|r| !able(r)) {
            drop(r);
        }
        if let Some(r) = &self.recognizer {
            return Ok(r.clone());
        }
        let english = NSLocale::localeWithLocaleIdentifier(ns_string!("en-US"));
        // SAFETY: the header's signatures; `init` may give nothing.
        let r: Option<Retained<NSObject>> = unsafe {
            let new: Allocated<NSObject> = msg_send![self.classes.recognizer, alloc];
            msg_send![new, initWithLocale: &*english]
        };
        let r = r.ok_or(Why::NotOnThisMac)?;
        // The answers come on a thread of their own and not on the main one, which has the menu to draw.
        let queue = NSOperationQueue::new();
        // SAFETY: a property of the recognizer, which keeps the queue.
        let (): () = unsafe { msg_send![&*r, setQueue: &*queue] };
        for _ in 0..TRIES.0 {
            if able(&r) {
                self.recognizer = Some(r.clone());
                return Ok(r);
            }
            sleep(TRIES.1);
        }
        Err(Why::NotOnThisMac)
    }

    /// Only after both questions have a yes.
    pub fn begin(&mut self, hints: &[String]) -> Result<(), Why> {
        self.close();
        let recognizer = self.recognizer()?;
        let hints: Vec<_> = hints.iter().map(|h| NSString::from_str(h)).collect();
        let hints = NSArray::from_retained_slice(&hints);
        let (yes, no) = (Bool::YES, Bool::NO);
        // SAFETY: the header's signatures. `requiresOnDeviceRecognition` is what keeps the sound on this Mac.
        let request: Retained<NSObject> = unsafe {
            let new: Allocated<NSObject> = msg_send![self.classes.request, alloc];
            let request: Retained<NSObject> = msg_send![new, init];
            let (): () = msg_send![&*request, setRequiresOnDeviceRecognition: yes];
            let (): () = msg_send![&*request, setShouldReportPartialResults: yes];
            let (): () = msg_send![&*request, setAddsPunctuation: no];
            let (): () = msg_send![&*request, setTaskHint: ANY_KIND];
            let (): () = msg_send![&*request, setContextualStrings: &*hints];
            request
        };
        // SAFETY: the property that was just set.
        let stays_here: Bool = unsafe { msg_send![&*request, requiresOnDeviceRecognition] };
        if !stays_here.as_bool() {
            return Err(Why::NotOnThisMac);
        }
        let (to, words) = channel();
        let done = RcBlock::new(move |result: *mut NSObject, error: *mut NSError| {
            // SAFETY: macOS gives either, alive during the call.
            unsafe { tell(&to, result.as_ref(), error.as_ref()) }
        });
        let done: &Block<OnWords> = &done;
        // SAFETY: the header's signature; the recognizer keeps the block.
        let task: Option<Retained<NSObject>> = unsafe {
            msg_send![&*recognizer, recognitionTaskWithRequest: &*request, resultHandler: done]
        };
        (self.request, self.task, self.words) = (Some(request), task, Some(words));
        if self.task.is_none() {
            Err(Why::Broken)
        } else {
            Ok(())
        }
    }
    pub fn give(&mut self, sound: &[f32], rate: f64) {
        if let Some(request) = &self.request
            && let Some(buffer) = self.classes.buffer(sound, rate)
        {
            // SAFETY: the header's signature; the request keeps the buffer, and nobody writes to it any more.
            let (): () = unsafe { msg_send![&**request, appendAudioPCMBuffer: &*buffer] };
        }
    }
    pub fn heard(&mut self) -> Option<Hearing> {
        self.words.as_ref()?.try_recv().ok()
    }
    /// That was all of the sound.
    pub fn end(&mut self) {
        if let Some(request) = self.request.take() {
            // SAFETY: the header's signature. Once: the request is given up here.
            let (): () = unsafe { msg_send![&*request, endAudio] };
        }
    }
    pub fn close(&mut self) {
        self.words = None;
        self.request = None;
        if let Some(task) = self.task.take() {
            // SAFETY: the header's signature. One that is done already takes no notice.
            let (): () = unsafe { msg_send![&*task, cancel] };
        }
    }
}
impl Classes {
    /// The sound in Apple's own form: one channel of 32-bit floats.
    pub(super) fn buffer(&self, sound: &[f32], rate: f64) -> Option<Retained<NSObject>> {
        let frames = u32::try_from(sound.len()).ok().filter(|n| *n > 0)?;
        // SAFETY: the headers' signatures; both `init` may give nothing.
        unsafe {
            let new: Allocated<NSObject> = msg_send![self.format, alloc];
            let format: Option<Retained<NSObject>> =
                msg_send![new, initStandardFormatWithSampleRate: rate, channels: 1_u32];
            let new: Allocated<NSObject> = msg_send![self.buffer, alloc];
            let buffer: Option<Retained<NSObject>> =
                msg_send![new, initWithPCMFormat: &*format?, frameCapacity: frames];
            let buffer = buffer?;
            let (): () = msg_send![&*buffer, setFrameLength: frames];
            let channels: *const *mut f32 = msg_send![&*buffer, floatChannelData];
            let into = channels.as_ref().filter(|c| !c.is_null())?;
            // It has room for `frames`, and nobody else knows it yet.
            std::ptr::copy_nonoverlapping(sound.as_ptr(), *into, sound.len());
            Some(buffer)
        }
    }
}

/// # Safety
/// `result` is an `SFSpeechRecognitionResult`.
unsafe fn tell(to: &Sender<Hearing>, result: Option<&NSObject>, error: Option<&NSError>) {
    let hearing = if let Some(error) = error {
        failed(&error.domain().to_string(), error.code())
    } else if let Some(result) = result {
        // SAFETY: the caller's word, and the headers' signatures.
        let (all, is_last): (Retained<NSArray<NSObject>>, Bool) = unsafe {
            (
                msg_send![result, transcriptions],
                msg_send![result, isFinal],
            )
        };
        let text = |t: Retained<NSObject>| {
            // SAFETY: the array has `SFTranscription`s.
            let text: Retained<NSString> = unsafe { msg_send![&*t, formattedString] };
            text.to_string()
        };
        let all: Vec<String> = all.to_vec().into_iter().map(text).collect();
        if is_last.as_bool() {
            Hearing::Last(all)
        } else {
            Hearing::Part(all)
        }
    } else {
        return;
    };
    // Nobody waits for it any more: good.
    let _ = to.send(hearing);
}
/// Apple's list: developer.apple.com/documentation/speech/sfspeechrecognitiontask/error
pub(crate) fn failed(domain: &str, code: isize) -> Hearing {
    match (domain, code) {
        ("kAFAssistantErrorDomain", 1110) => Hearing::NoSpeech,
        ("kAFAssistantErrorDomain", 1700) => Hearing::Failed(Why::Speech),
        // "Assets are not installed", "Siri or Dictation is disabled".
        ("kLSRErrorDomain", 102 | 201) => Hearing::Failed(Why::NotOnThisMac),
        _ => Hearing::Failed(Why::Broken),
    }
}

/// Every call above, compared with what macOS has: is it there, and with these types? Calls none of them. A wrong one would
/// otherwise be found during play, as a crash.
#[cfg(test)]
pub(crate) fn wrong_calls() -> Vec<String> {
    use objc2::{
        encode::EncodeArguments, encode::EncodeReturn, runtime::AnyObject, runtime::Sel, sel,
    };
    fn check<A: EncodeArguments, R: EncodeReturn>(bad: &mut Vec<String>, c: &AnyClass, sel: Sel) {
        if let Err(e) = c.verify_sel::<A, R>(sel) {
            bad.push(format!(
                "{} {}: {e}",
                c.name().to_string_lossy(),
                sel.name().to_string_lossy()
            ));
        }
    }
    type Any = *mut AnyObject;
    let c = Classes::load().expect("the frameworks");
    let named = |name: &CStr| AnyClass::get(name).unwrap_or_else(|| panic!("{name:?}"));
    let result = named(c"SFSpeechRecognitionResult");
    let task = named(c"SFSpeechRecognitionTask");
    let text = named(c"SFTranscription");
    let bad = &mut Vec::new();
    check::<(Any,), NSInteger>(
        bad,
        c.device.metaclass(),
        sel!(authorizationStatusForMediaType:),
    );
    check::<(Any, &Block<OnMicrophone>), ()>(
        bad,
        c.device.metaclass(),
        sel!(requestAccessForMediaType:completionHandler:),
    );
    check::<(), NSInteger>(bad, c.recognizer.metaclass(), sel!(authorizationStatus));
    check::<(&Block<OnSpeech>,), ()>(bad, c.recognizer.metaclass(), sel!(requestAuthorization:));
    check::<(Any,), Any>(bad, c.recognizer, sel!(initWithLocale:));
    check::<(Any,), ()>(bad, c.recognizer, sel!(setQueue:));
    check::<(), Bool>(bad, c.recognizer, sel!(supportsOnDeviceRecognition));
    check::<(), Bool>(bad, c.recognizer, sel!(isAvailable));
    check::<(Any, &Block<OnWords>), Any>(
        bad,
        c.recognizer,
        sel!(recognitionTaskWithRequest:resultHandler:),
    );
    check::<(), Any>(bad, c.request, sel!(init));
    check::<(Bool,), ()>(bad, c.request, sel!(setRequiresOnDeviceRecognition:));
    check::<(), Bool>(bad, c.request, sel!(requiresOnDeviceRecognition));
    check::<(Bool,), ()>(bad, c.request, sel!(setShouldReportPartialResults:));
    check::<(Bool,), ()>(bad, c.request, sel!(setAddsPunctuation:));
    check::<(NSInteger,), ()>(bad, c.request, sel!(setTaskHint:));
    check::<(Any,), ()>(bad, c.request, sel!(setContextualStrings:));
    check::<(Any,), ()>(bad, c.request, sel!(appendAudioPCMBuffer:));
    check::<(), ()>(bad, c.request, sel!(endAudio));
    check::<(), ()>(bad, task, sel!(cancel));
    check::<(), Any>(bad, result, sel!(transcriptions));
    check::<(), Bool>(bad, result, sel!(isFinal));
    check::<(), Any>(bad, text, sel!(formattedString));
    std::mem::take(bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Apple's sound buffer is only memory: no microphone, no question.
    #[test]
    fn sound_arrives_in_apples_buffer() {
        let c = Classes::load().expect("the frameworks");
        assert_eq!(c.audio.to_string(), "soun");
        let sound: Vec<f32> = (0..960).map(|i| i as f32 / 960.0).collect();
        let buffer = c.buffer(&sound, 48_000.0).expect("a buffer");
        // SAFETY: the headers' signatures; the buffer has as many frames as it says.
        let back = unsafe {
            let frames: u32 = msg_send![&*buffer, frameLength];
            let channels: *const *mut f32 = msg_send![&*buffer, floatChannelData];
            std::slice::from_raw_parts(*channels, frames as usize)
        };
        assert_eq!(back, sound);
        assert!(c.buffer(&[], 48_000.0).is_none());
    }
}
