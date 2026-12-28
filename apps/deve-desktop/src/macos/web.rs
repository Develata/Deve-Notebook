//! One ephemeral data task per explicit gesture. No default redirect handling.
use super::*;
use deve_shell::{BODY_LIMIT, ImageFailure, ImageRequest};
use objc2::AnyThread;
use std::{sync::Mutex, task::Waker};

struct Transfer {
    request: Option<ImageRequest>,
    body: Vec<u8>,
    redirect: Option<String>,
    failure: Option<ImageFailure>,
    hops: u8,
    wake: Waker,
}
// Use Foundation's IDNA conversion for both the frame and the request.
pub(super) fn address(raw: &str) -> Option<String> {
    let (_, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty()
        || authority.ends_with(':')
        || authority.contains(['@', '%'])
        || raw.contains(['\\', ' '])
        || deve_shell::printable(raw) != raw
    {
        return None;
    }
    let url = NSURL::URLWithString(&NSString::from_str(raw))?;
    let absolute = url.absoluteString()?.to_string();
    let (scheme, tail) = absolute.split_once("://")?;
    let wire = tail.split(['/', '?', '#']).next()?;
    let parts = NSURLComponents::componentsWithURL_resolvingAgainstBaseURL(&url, false)?;
    let mut host = parts.encodedHost()?.to_string();
    if host.is_empty() || !host.is_ascii() {
        return None;
    }
    if host.contains([':', '[', ']']) {
        let ip = host.trim_start_matches('[').trim_end_matches(']');
        ip.parse::<std::net::Ipv6Addr>().ok()?;
        host = format!("[{ip}]");
    }
    if let Some(port) = url.port() {
        let port = port.to_string().parse::<u16>().ok()?;
        if port == 0 {
            return None;
        }
        host.push_str(&format!(":{port}"));
    }
    (matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        && host.eq_ignore_ascii_case(wire)
        && url.user().is_none()
        && url.password().is_none())
    .then_some(absolute)
}
fn checked(raw: &str) -> Option<Retained<NSURL>> {
    let canonical = address(raw)?;
    (canonical == raw).then(|| NSURL::URLWithString(&NSString::from_str(raw)))?
}
fn body_fits(used: usize, chunk: usize) -> bool {
    chunk <= BODY_LIMIT - used
}
fn response(status: Option<isize>, error: bool) -> Result<(), ImageFailure> {
    if error || status.is_none() {
        Err(ImageFailure::Unreachable)
    } else if status != Some(200) {
        Err(ImageFailure::Refused)
    } else {
        Ok(())
    }
}
fn redirect_policy(old: &NSURL, new: &NSURL) -> Result<bool, ImageFailure> {
    if downgrade(old, new) {
        return Err(ImageFailure::Insecure);
    }
    Ok(follow(old, new))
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
            }else if let Some(why)=t.failure{
                job.fail(why)
            }else{
                let status=task.response().and_then(|r|r.downcast::<NSHTTPURLResponse>().ok()).map(|r|r.statusCode());
                match response(status,error.is_some()){
                    Ok(())=>job.complete(&t.body),
                    Err(why)=>job.fail(why),
                }
            }
            t.wake.wake_by_ref()
        }
    }
    // SAFETY: received bytes are copied only for the duration of the bounded transfer.
    unsafe impl NSURLSessionDataDelegate for Reader{
        #[unsafe(method(URLSession:dataTask:didReceiveData:))]
        fn data(&self,_:&NSURLSession,task:&NSURLSessionDataTask,chunk:&NSData){
            let mut t=self.ivars().lock().unwrap();
            if t.failure.is_some() || t.redirect.is_some(){return}
            if !body_fits(t.body.len(),chunk.length()){
                t.failure=Some(ImageFailure::TooLarge);
                drop(t);
                task.cancel()
            }else{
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
            t.failure=Some(ImageFailure::Address);
            if t.hops<=8 && let Some(from)=old.URL() && let Some(url)=new.URL().and_then(|u|u.absoluteString())
                &&let Some(to)=checked(&url.to_string()){
                match redirect_policy(&from,&to){
                    Ok(true)=>{t.failure=None;next=std::ptr::from_ref(new)}
                    Ok(false)=>t.redirect=Some(url.to_string()),
                    Err(why)=>t.failure=Some(why),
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
        job.fail(ImageFailure::Address);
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
        failure: None,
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
fn web_authorities() {
    assert!(checked("https://[::1]:8080/p").is_some());
    let ascii = address("https://bücher.example/p").unwrap();
    assert_eq!(ascii, "https://xn--bcher-kva.example/p");
    assert!(checked(&ascii).is_some());
    for bad in [
        "https://[bad]/x",
        "http://a:65536/",
        "http://a:",
        "https://user@a",
    ] {
        assert!(address(bad).is_none(), "{bad}");
    }
}
#[test]
fn web_response_limits() {
    assert!(body_fits(BODY_LIMIT - 2, 2));
    assert!(!body_fits(BODY_LIMIT - 2, 3));
    assert!(!body_fits(0, BODY_LIMIT + 1));
    assert_eq!(response(Some(200), false), Ok(()));
    for status in [401, 500] {
        assert_eq!(response(Some(status), false), Err(ImageFailure::Refused))
    }
    assert_eq!(response(None, true), Err(ImageFailure::Unreachable));
}
#[test]
fn web_policy() {
    let https = checked("https://example.org/a").unwrap();
    let http = checked("http://example.org/a").unwrap();
    assert_eq!(redirect_policy(&https, &http), Err(ImageFailure::Insecure));
    assert_eq!(redirect_policy(&http, &https), Ok(true));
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
