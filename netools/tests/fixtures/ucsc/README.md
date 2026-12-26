# Answers of the UCSC programs

`in.chain`, `r.fa` and `q.fa` are random (60 chains, five reference and five
query sequences, soft-masked bases and runs of N, both strands, gaps on one and
on both sides, query names with `_hap`), with a few comment lines. Nothing in
them is real. The other files are what the programs of
<https://hgdownload.soe.ucsc.edu/admin/exe/linux.x86_64/> made of them:

```bash
faToTwoBit r.fa r.2bit; faToTwoBit q.fa q.2bit
chainNet -minSpace=1 -minScore=0 in.chain r.sizes q.sizes raw.net q.raw.net
netSyntenic raw.net syntenic.net
netSyntenic q.raw.net q.syntenic.net
# noted.net is syntenic.net with more comment lines, some between its fills
netChainSubset -gapOut=subset.gaps noted.net in.chain subset.chain
netChainSubset -splitOnInsert noted.net in.chain subset.split.chain
netChainSubset -wholeChains noted.net in.chain subset.whole.chain
netChainSubset -type=nonSyn noted.net in.chain subset.nonSyn.chain
netToAxt noted.net in.chain r.2bit q.2bit net.axt
netToAxt -noSplit noted.net in.chain r.2bit q.2bit net.nosplit.axt
netToAxt -maxGap=20 noted.net in.chain r.2bit q.2bit net.gap20.axt
axtSort net.axt net.sorted.axt
axtToMaf -tPrefix=ref. -qPrefix=qry. net.sorted.axt r.sizes q.sizes net.maf
```

The files of the reciprocal best come from the commands of `doRecipBest.pl`:

```bash
netChainSubset noted.net in.chain stdout | chainStitchId stdin over.chain
chainStitchId over.chain stdout | chainSwap stdin stdout | chainSort stdin tBest.chain
chainPreNet tBest.chain q.sizes r.sizes stdout \
  | chainNet -minSpace=1 -minScore=0 stdin q.sizes r.sizes stdout /dev/null \
  | netSyntenic stdin rbest.qry.net
netChainSubset rbest.qry.net tBest.chain stdout | chainStitchId stdin rbest.qry.chain
chainSwap rbest.qry.chain stdout | chainSort stdin rbest.ref.chain
chainPreNet rbest.ref.chain r.sizes q.sizes stdout \
  | chainNet -minSpace=1 -minScore=0 stdin r.sizes q.sizes stdout /dev/null \
  | netSyntenic stdin rbest.ref.net
```

`canonical.paf` is what `paffy left_align r.fa q.fa --canonical` (cactus-bin
4.0.0) made of the PAF of `netools convert --to paf`. For it the names of the
sequences got `r.` and `q.` in front, in both FASTA files too, since paffy knows
sequences by name alone.
