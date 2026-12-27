# netools rbest

Make the reciprocal best chains and NETs. The four outputs are those of UCSC's
`doRecipBest.pl`, byte for byte, without the files in between.

## Synopsis

```text
netools rbest <CHAIN> [--net <NET>]
              (--reference-sizes <PATH> | --reference-2bit <PATH>)
              (--query-sizes <PATH> | --query-2bit <PATH>)
              [--reference-net <PATH>] [--reference-chain <PATH>]
              [--query-net <PATH>] [--query-chain <PATH>]
              [--table <FILE.parquet> | --table <STORE> --species <NAME>]
```

`CHAIN` has the chains that a NET uses, like the liftOver files of UCSC. With
`--net` it has all chains, and they are cut to that NET first.

Chains may have blocks of 0 bases, like `0 5 5`:
the NETs follow `chainNet` there too. Where `chainNet` ends with a failed assertion,
because a fill would have nothing but one block of 0 bases, or writes a fill at
2147483647, this is an error with the id of the chain.

## What it does

1. Join the parts of each chain (`chainStitchId`), swap them and sort them by score.
2. Make a NET of them on the query (`chainPreNet`, `chainNet`, `netSyntenic`). Cut
   and join the chains by it: `--query-net` and `--query-chain`.
3. Swap these back, and make the NET on the reference: `--reference-chain` and
   `--reference-net`.

`--table` (feature `table`) writes the chains on the reference, cut to their NET, as the
net layer of a `chaintools` table. It is the file that `netools subset
--split-on-insert --rbest-chains --table` makes of `--reference-net` and
`--reference-chain`, but these are not written. `is_rbest` is true for all of it. As in
the NET, a chain is not in it if `chainPreNet` leaves it out, because better chains span
it: for hg38 and mm39 these are 13 chains with one base each.

The sizes are used in the order of their files, as `chainNet` does, so the order of
the sections is that of the size files.

## Example

```sh
netools rbest hg38ToMm39.over.chain.gz \
  --reference-sizes hg38.chrom.sizes --query-sizes mm39.chrom.sizes \
  --reference-net hg38.mm39.rbest.net --reference-chain hg38.mm39.rbest.chain \
  --query-net mm39.hg38.rbest.net --query-chain mm39.hg38.rbest.chain
```

## Global flags

`--threads`, `--log-level`, `--parse-mode`, `--gzip`/`--no-gzip`.
