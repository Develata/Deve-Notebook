import subprocess, hashlib, sys, json, time
W="/Users/develata/gitclone/Deve-Notebook-p4b"
O="/private/tmp/claude-501/s/772134967137/scratchpad/p4b/verify"
DEVE=["cargo","test","--locked","-p","deve","--lib","--"]
LED=["cargo","test","--locked","-p","deve-ledger","--features","store,testkit","--test","settlement","--"]
M=[
 ("M1 genesis rule off","apps/deve/src/identity_store.rs","                && !self.empty()?\n","                && false\n",DEVE+["round_trip_before_signature_and_ordinary_genesis_settlement","process_races_and_interleaved_raw_resend"]),
 ("M2 emptiness skips requests","crates/deve-ledger/src/store/identity.rs","[Tab::Ops, Tab::Pending, Tab::Requests]","[Tab::Ops, Tab::Pending]",DEVE+["empty_includes_claim_parked_rejected_and_author_is_unique"]),
 ("M3 frameless batch replanned at tip","apps/deve/src/entries/batch.rs","None => chain.frames(&batch.grants, batch.start, None)?,","None => chain.frames(&record.live(store)?.0, batch.start, None)?,",DEVE+["frameless_batch_uses_original_grants_and_matching_receipt"]),
 ("M4 no realpath recheck after open","apps/deve/src/init.rs","        if fs::canonicalize(places.store).ok().as_deref() != Some(instance.as_path()) {","        if false && fs::canonicalize(places.store).ok().as_deref() != Some(instance.as_path()) {",DEVE+["moved_or_replaced_ledger_and_failed_parent_fsync"]),
 ("M5 tip heads ignore revocations","crates/deve-ledger/src/store/identity.rs","                for table in [Tab::Grants, Tab::Revocations] {","                for table in [Tab::Grants] {",DEVE+["v1_reference_closure_heads_and_revocation_past","v2_device_flood_default_and_earlier_cut","batch_kill_resume_chains_on_own_tail_and_warns"]),
 ("M6 encoder form byte","crates/deve-model/src/request.rs","sink(&[0x02]);","sink(&[0x03]);",LED+["entry_digest_vectors_and_conflicts"]),
]
res=[]
for name,f,old,new,cmd in M:
    p=f"{W}/{f}"; src=open(p,"rb").read(); h0=hashlib.sha256(src).hexdigest()
    s=src.decode()
    assert s.count(old)==1,(name,s.count(old))
    open(p,"w").write(s.replace(old,new))
    t=time.time()
    r=subprocess.run(cmd,cwd=W,capture_output=True,text=True)
    open(p,"wb").write(src)
    h1=hashlib.sha256(open(p,"rb").read()).hexdigest()
    log=r.stdout+r.stderr
    open(f"{O}/{name.split()[0]}.log","w").write(log)
    failed=[l for l in log.splitlines() if l.startswith("test ") and l.endswith("FAILED")]
    res.append(dict(m=name,exit=r.returncode,failed=failed,compile_err="error[E" in log,restored=h0==h1,secs=round(time.time()-t)))
    print(res[-1],flush=True)
json.dump(res,open(f"{O}/mutations.json","w"),indent=1)
