//! The calls into macOS, and nothing that decides anything.
//!
//! * **Sound:** Core Audio, one device by its number: the Mac's own microphone ([`microphone`]). Neither the Mac's choice of
//!   input or output nor any setting of a device is touched, so the players' sound stays as it is.
//! * **Words:** `SFSpeechRecognizer` with `requiresOnDeviceRecognition` ([`speech`]). If macOS cannot do that here, nothing
//!   is opened: without it the sound would go to Apple.
//! * **Nothing stays:** the sound is in one ring in memory, wiped at the end. The words are in the answer only.
//!
//! macOS ENDS a program that asks without its sentences in Info.plist. [`TheMac::allowed`] looks for both before anything
//! else, so a test program gets [`Allowed::Never`] and goes no further.
mod microphone;
mod ring;
mod speech;

use crate::{
    Why,
    session::{Allowed, Hearing, Mac, Question},
};
use microphone::Microphone;
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSBundle, NSString, ns_string};
use speech::Speech;

#[cfg(test)]
pub(crate) use {
    ring::Ring,
    speech::{failed, wrong_calls},
};

#[derive(Default)]
pub(crate) struct TheMac {
    microphone: Microphone,
    speech: Option<Speech>,
}
impl TheMac {
    pub fn new() -> Self {
        Self::default()
    }
}
pub(crate) fn has_sentences() -> bool {
    let bundle = NSBundle::mainBundle();
    let keys = [
        ns_string!("NSMicrophoneUsageDescription"),
        ns_string!("NSSpeechRecognitionUsageDescription"),
    ];
    keys.iter().all(|key| {
        let sentence = bundle.objectForInfoDictionaryKey(key);
        let sentence = sentence.and_then(|s| s.downcast::<NSString>().ok());
        sentence.is_some_and(|s| !s.to_string().trim().is_empty())
    })
}
impl Mac for TheMac {
    fn has_microphone(&mut self) -> bool {
        microphone::own().is_some()
    }
    fn allowed(&mut self, question: Question) -> Allowed {
        autoreleasepool(|_| {
            if !has_sentences() {
                return Allowed::Never;
            }
            if self.speech.is_none() {
                self.speech = Speech::load();
            }
            // Without the frameworks there is nothing to ask.
            self.speech
                .as_ref()
                .map_or(Allowed::Never, |s| s.allowed(question))
        })
    }
    fn ask(&mut self, question: Question) {
        autoreleasepool(|_| {
            if let Some(speech) = self.speech.as_mut().filter(|_| has_sentences()) {
                speech.ask(question);
            }
        });
    }
    fn open(&mut self, hints: &[String]) -> Result<(), Why> {
        autoreleasepool(|_| {
            let speech = self.speech.as_mut().ok_or(Why::Broken)?;
            // Asked again right here: nothing below may run without both.
            for (question, why) in [
                (Question::Microphone, Why::Microphone),
                (Question::Speech, Why::Speech),
            ] {
                if speech.allowed(question) != Allowed::Yes {
                    return Err(why);
                }
            }
            speech.begin(hints)?;
            self.microphone.open()
        })
    }
    fn sound(&mut self, into: &mut Vec<f32>) -> f64 {
        self.microphone.take(into);
        let rate = self.microphone.rate();
        if let Some(speech) = self.speech.as_mut().filter(|_| !into.is_empty()) {
            autoreleasepool(|_| speech.give(into, rate));
        }
        rate
    }
    fn heard(&mut self) -> Option<Hearing> {
        self.speech.as_mut()?.heard()
    }
    fn end(&mut self) {
        self.microphone.close();
        let mut rest = Vec::new();
        self.sound(&mut rest);
        rest.fill(0.0);
        if let Some(speech) = &mut self.speech {
            autoreleasepool(|_| speech.end());
        }
    }
    fn close(&mut self) {
        self.microphone.close();
        self.microphone.wipe();
        if let Some(speech) = &mut self.speech {
            autoreleasepool(|_| speech.close());
        }
    }
}
impl Drop for TheMac {
    fn drop(&mut self) {
        self.close();
    }
}
