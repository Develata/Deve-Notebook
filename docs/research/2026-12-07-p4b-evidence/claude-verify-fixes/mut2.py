import subprocess, hashlib, json
W="/Users/develata/gitclone/Deve-Notebook-p4b"
O="/private/tmp/claude-501/s/772134967137/scratchpad/p4b/verify"
DEVE=["cargo","test","--locked","-p","deve","--lib","--"]
M=[
 ("M7 emptiness skips ops","crates/deve-ledger/src/store/identity.rs","[Tab::Ops, Tab::Pending, Tab::Requests]","[Tab::Pending, Tab::Requests]","synced_genesis_alone_refuses_init_and_raw_resend"),
 ("M8 card shown before terminal refusal","apps/deve/src/init.rs","        RequestStatus::Receipt(r) => {\n            return Err(","        RequestStatus::Receipt(r) => {\n            let _ = presenter(PaperCard::encode(root));\n            return Err(","terminal_refusal_keeps_the_frozen_request_and_replacement_keys_are_refused"),
 ("M9 atomic signs before size check","apps/deve/src/entries.rs","        require_size(bytes, limit, ids.len())?;\n        let frames = bodies.into_iter().map(CheckedBody::sign).collect();","        let frames: Vec<_> = bodies.into_iter().map(CheckedBody::sign).collect();\n        require_size(bytes, limit, ids.len())?;","atomic_size_no_send_and_revoke_by_grant"),
 ("M10 batch start unchecked","apps/deve/src/entries/batch.rs","if batch.start != tail || batch.grants.is_empty() {","if batch.grants.is_empty() {","batch_rejects_start_outside_the_recorded_tail"),
]
res=[]
for name,f,old,new,test in M:
    p=f"{W}/{f}"; src=open(p,"rb").read(); h0=hashlib.sha256(src).hexdigest(); s=src.decode()
    assert s.count(old)==1,(name,s.count(old))
    open(p,"w").write(s.replace(old,new))
    r=subprocess.run(DEVE+[test],cwd=W,capture_output=True,text=True)
    open(p,"wb").write(src); h1=hashlib.sha256(open(p,"rb").read()).hexdigest()
    log=r.stdout+r.stderr; open(f"{O}/{name.split()[0]}.log","w").write(log)
    res.append(dict(m=name,exit=r.returncode,failed=[l for l in log.splitlines() if l.endswith("FAILED") and l.startswith("test ")],ran=[l for l in log.splitlines() if l.startswith("test result")],compile_err="error[E" in log,restored=h0==h1))
    print(res[-1],flush=True)
json.dump(res,open(f"{O}/mutations2.json","w"),indent=1)
