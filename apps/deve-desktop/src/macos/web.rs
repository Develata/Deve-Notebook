//! One ephemeral data task per explicit gesture. No default redirect handling.
use super::*;
use deve_shell::{BODY_LIMIT, ImageRequest};
use objc2::AnyThread;
use std::{sync::Mutex, task::Waker};

struct Transfer {
    request: Option<ImageRequest>,
    body: Vec<u8>,
    redirect: Option<String>,
    refused: bool,
    hops: u8,
    wake: Waker,
}
fn checked(raw: &str) -> Option<Retained<NSURL>> {
    let url = NSURL::URLWithString(&NSString::from_str(raw))?;
    let scheme = url.scheme()?.to_string().to_ascii_lowercase();
    let authority = raw.split_once("://")?.1.split(['/', '?', '#']).next()?;
    let mut host = url.host()?.to_string();
    if let Some(port) = url.port() {
        host.push(':');
        host.push_str(&port.to_string())
    }
    (matches!(scheme.as_str(), "http" | "https")
        && !host.is_empty()
        && host.eq_ignore_ascii_case(authority)
        && url.user().is_none()
        && url.password().is_none()
        && !raw.contains('\\')
        && deve_shell::printable(raw) == raw)
        .then_some(url)
}
fn downgrade(old: &NSURL, new: &NSURL) -> bool {
    old.scheme()
        .is_some_and(|s| s.to_string().eq_ignore_ascii_case("https"))
        && new
            .scheme()
            .is_some_and(|s| s.to_string().eq_ignore_ascii_case("http"))
}
fn follow(old: &NSURL, new: &NSURL) -> bool {
    old.host()
        .zip(new.host())
        .is_some_and(|(a, b)| a.to_string().eq_ignore_ascii_case(&b.to_string()))
        && old.port() == new.port()
}

// Prefix of the system Blocks ABI, only for the synchronous invocation
// of Foundation's void (^)(NSURLRequest *) redirect continuation.
#[repr(C)]
struct Reply {
    isa: *const std::ffi::c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C-unwind" fn(&Reply, *const NSURLRequest),
}
// SAFETY: this opaque block reference is passed as @? by Foundation.
unsafe impl objc2::encode::RefEncode for Reply {
    const ENCODING_REF: objc2::encode::Encoding = objc2::encode::Encoding::Block;
}
define_class!(
    // SAFETY: only synchronized Rust ivars. The default delegate queue is serial.
    #[unsafe(super(NSObject))]
    #[ivars=Mutex<Transfer>]
    struct Reader;
    // SAFETY: inherited NSObject protocol, session owns the delegate through completion.
    unsafe impl NSObjectProtocol for Reader{}
    // SAFETY: no authentication overrides or main-thread state.
    unsafe impl NSURLSessionDelegate for Reader{}
    // SAFETY: delegate selectors match Foundation's request and data callbacks.
    unsafe impl NSURLSessionTaskDelegate for Reader{
        #[unsafe(method(URLSession:task:didCompleteWithError:))]
        fn done(&self,_:&NSURLSession,task:&NSURLSessionTask,error:Option<&NSError>){
            let mut t=self.ivars().lock().unwrap();
            let Some(job)=t.request.take() else{return};
            if let Some(url)=t.redirect.take(){
                job.redirect(url)
            }else if error.is_none()&&!t.refused&&task.response().and_then(|r|r.downcast::<NSHTTPURLResponse>().ok()).is_some_and(|r|r.statusCode()==200){
                job.complete(&t.body)
            }else{drop(job)}
            t.wake.wake_by_ref()
        }
    }
    // SAFETY: received bytes are copied only for the duration of the bounded transfer.
    unsafe impl NSURLSessionDataDelegate for Reader{
        #[unsafe(method(URLSession:dataTask:didReceiveData:))]
        fn data(&self,_:&NSURLSession,task:&NSURLSessionDataTask,chunk:&NSData){
            let mut t=self.ivars().lock().unwrap();
            if chunk.length()>BODY_LIMIT-t.body.len(){
                t.refused=true;
                drop(t);
                task.cancel()
            }else if !t.refused&&t.redirect.is_none(){
                // SAFETY: immutable callback argument, borrowed only inside the callback.
                t.body.extend_from_slice(unsafe{chunk.as_bytes_unchecked()})
            }
        }
    }
    impl Reader{
        #[unsafe(method(URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:))]
        fn redirect(&self,_:&NSURLSession,_:&NSURLSessionTask,old:&NSHTTPURLResponse,new:&NSURLRequest,reply:&Reply){
            let mut t=self.ivars().lock().unwrap();
            t.hops+=1;
            let mut next=std::ptr::null();
            t.refused=true;
            if t.hops<=8 && let Some(from)=old.URL() && let Some(url)=new.URL().and_then(|u|u.absoluteString())
                &&let Some(to)=checked(&url.to_string()) && !downgrade(&from,&to){
                if follow(&from,&to){
                    t.refused=false;
                    next=std::ptr::from_ref(new)
                }else{
                    t.redirect=Some(url.to_string())
                }
            }
            drop(t);
            // SAFETY: the system supplies a live continuation with exactly
            // this signature. Call it once inline, nil declines the redirect.
            unsafe{(reply.invoke)(reply,next)}
        }
    }
);
pub(super) fn start(job: ImageRequest, wake: Waker) {
    let Some(url) = checked(job.url()) else {
        drop(job);
        wake.wake();
        return;
    };
    let config = NSURLSessionConfiguration::ephemeralSessionConfiguration();
    config.setHTTPShouldSetCookies(false);
    config.setHTTPCookieStorage(None);
    config.setURLCache(None);
    config.setURLCredentialStorage(None);
    config.setTimeoutIntervalForResource(30.);
    let reader = Reader::alloc().set_ivars(Mutex::new(Transfer {
        request: Some(job),
        body: vec![],
        redirect: None,
        refused: false,
        hops: 0,
        wake,
    }));
    // SAFETY: initialize the NSObject once, then use the system serial delegate queue.
    let reader: Retained<Reader> = unsafe { msg_send![super(reader), init] };
    // SAFETY: no custom queue. Reader retains no UI state or session.
    let session = unsafe {
        NSURLSession::sessionWithConfiguration_delegate_delegateQueue(
            &config,
            Some(ProtocolObject::from_ref(&*reader)),
            None,
        )
    };
    session.dataTaskWithURL(&url).resume();
    session.finishTasksAndInvalidate()
}
#[test]
fn web_policy() {
    let https = checked("https://example.org/a").unwrap();
    let http = checked("http://example.org/a").unwrap();
    assert!(downgrade(&https, &http));
    assert!(!downgrade(&http, &https));
    assert!(follow(&http, &https));
    assert!(!follow(
        &https,
        &checked("https://other.example.com").unwrap()
    ));
    for url in [
        "file:///a",
        "//example.org",
        "http://user@example.org",
        "https://example.org\\@wrong.invalid",
    ] {
        assert!(checked(url).is_none());
    }
}
