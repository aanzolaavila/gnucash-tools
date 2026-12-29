"""Prueba de humo end-to-end del gnucash-engine-server.

Genera los stubs desde proto/ y ejercita cuentas, transacciones, precios y
las validaciones. Uso:

    python smoke_test.py --target localhost:50051 --proto ../../proto
"""
import argparse
import importlib
import pathlib
import sys
import tempfile

import grpc
from grpc_tools import protoc


def load_stubs(proto_root: pathlib.Path):
    out = pathlib.Path(tempfile.mkdtemp(prefix="gnc_stubs_"))
    rc = protoc.main([
        "protoc", f"-I{proto_root}", f"--python_out={out}", f"--grpc_python_out={out}",
        str(proto_root / "gnucash/v1/gnucash.proto"),
    ])
    if rc != 0:
        sys.exit("protoc failed")
    sys.path.insert(0, str(out))
    return (importlib.import_module("gnucash.v1.gnucash_pb2"),
            importlib.import_module("gnucash.v1.gnucash_pb2_grpc"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--target", default="localhost:50051")
    ap.add_argument("--proto", default=str(pathlib.Path(__file__).parents[2] / "proto"))
    args = ap.parse_args()
    pb, rpc = load_stubs(pathlib.Path(args.proto))

    ch = grpc.insecure_channel(args.target)
    grpc.channel_ready_future(ch).result(timeout=10)
    books = rpc.BookServiceStub(ch)
    accounts = rpc.AccountServiceStub(ch)
    txns = rpc.TransactionServiceStub(ch)
    prices = rpc.PriceServiceStub(ch)

    usd = pb.CommodityRef(namespace="CURRENCY", mnemonic="USD")
    ref = lambda name: pb.AccountRef(full_name=name)
    money = lambda cents: pb.Numeric(num=cents, denom=100)
    failures = []

    def expect_error(label, code, fn):
        try:
            fn()
        except grpc.RpcError as e:
            ok = e.code() == code
            print(f"  {'OK ' if ok else 'BAD'} {label}: {e.code().name} - {e.details()}")
            if not ok:
                failures.append(label)
            return
        print(f"  BAD {label}: no error")
        failures.append(label)

    info = books.GetBookInfo(pb.GetBookInfoRequest())
    print(f"book: {info.uri} gnucash={info.gnucash_version} mode={info.session_mode} "
          f"accounts={info.account_count}")

    existing = {a.full_name for a in accounts.ListAccounts(pb.ListAccountsRequest()).accounts}
    for name, typ, parent, placeholder in [
        ("Activos", pb.ACCOUNT_TYPE_ASSET, None, True),
        ("Banco", pb.ACCOUNT_TYPE_BANK, "Activos", False),
        ("Gastos", pb.ACCOUNT_TYPE_EXPENSE, None, True),
        ("Comida", pb.ACCOUNT_TYPE_EXPENSE, "Gastos", False),
    ]:
        full = f"{parent}:{name}" if parent else name
        if full in existing:
            continue
        req = pb.CreateAccountRequest(name=name, type=typ, commodity=usd, placeholder=placeholder)
        if parent:
            req.parent.CopyFrom(ref(parent))
        print(f"  created {accounts.CreateAccount(req).full_name}")

    t = txns.CreateTransaction(pb.CreateTransactionRequest(
        post_date=pb.Date(year=2026, month=12, day=15), currency="USD",
        description="Supermercado", num="A-1",
        splits=[pb.SplitInput(account=ref("Gastos:Comida"), value=money(4550), memo="mercado"),
                pb.SplitInput(account=ref("Activos:Banco"), value=money(-4550))]))
    print(f"  created transaction {t.guid} splits={len(t.splits)}")
    got = txns.GetTransaction(pb.GetTransactionRequest(guid=t.guid))
    assert got.description == "Supermercado" and got.post_date.day == 15, got

    print("validations:")
    expect_error("unbalanced", grpc.StatusCode.INVALID_ARGUMENT, lambda: txns.CreateTransaction(
        pb.CreateTransactionRequest(post_date=pb.Date(year=2026, month=12, day=15), currency="USD",
            splits=[pb.SplitInput(account=ref("Gastos:Comida"), value=money(100)),
                    pb.SplitInput(account=ref("Activos:Banco"), value=money(-99))])))
    expect_error("placeholder account", grpc.StatusCode.FAILED_PRECONDITION, lambda: txns.CreateTransaction(
        pb.CreateTransactionRequest(post_date=pb.Date(year=2026, month=12, day=15), currency="USD",
            splits=[pb.SplitInput(account=ref("Gastos"), value=money(100)),
                    pb.SplitInput(account=ref("Activos:Banco"), value=money(-100))])))
    expect_error("sub-cent precision", grpc.StatusCode.INVALID_ARGUMENT, lambda: txns.CreateTransaction(
        pb.CreateTransactionRequest(post_date=pb.Date(year=2026, month=12, day=15), currency="USD",
            splits=[pb.SplitInput(account=ref("Gastos:Comida"), value=pb.Numeric(num=1001, denom=1000)),
                    pb.SplitInput(account=ref("Activos:Banco"), value=pb.Numeric(num=-1001, denom=1000))])))
    expect_error("unknown account", grpc.StatusCode.NOT_FOUND, lambda: accounts.GetAccount(
        pb.GetAccountRequest(account=ref("No:Existe"))))
    expect_error("duplicate account", grpc.StatusCode.ALREADY_EXISTS, lambda: accounts.CreateAccount(
        pb.CreateAccountRequest(name="Banco", type=pb.ACCOUNT_TYPE_BANK, commodity=usd,
                                parent=ref("Activos"))))
    expect_error("incompatible parent type", grpc.StatusCode.INVALID_ARGUMENT, lambda: accounts.CreateAccount(
        pb.CreateAccountRequest(name="Raro", type=pb.ACCOUNT_TYPE_INCOME, commodity=usd,
                                parent=ref("Activos"))))
    expect_error("invalid date", grpc.StatusCode.INVALID_ARGUMENT, lambda: txns.CreateTransaction(
        pb.CreateTransactionRequest(post_date=pb.Date(year=2026, month=2, day=30), currency="USD",
            splits=[pb.SplitInput(account=ref("Gastos:Comida"), value=money(1)),
                    pb.SplitInput(account=ref("Activos:Banco"), value=money(-1))])))

    p = prices.AddPrice(pb.AddPriceRequest(
        commodity=pb.CommodityRef(namespace="CURRENCY", mnemonic="EUR"), currency="USD",
        date=pb.Date(year=2026, month=12, day=19), value=pb.Numeric(num=10850, denom=10000),
        replace_existing=True))
    print(f"price: 1 {p.commodity.mnemonic} = {p.value.num}/{p.value.denom} {p.currency} "
          f"source={p.source} type={p.type}")

    # Lo que la GUI pregunta, el API lo rechaza salvo confirmación (ADR 0005).
    print("confirmations:")
    expect_error("replace price", grpc.StatusCode.ALREADY_EXISTS, lambda: prices.AddPrice(
        pb.AddPriceRequest(commodity=p.commodity, currency="USD", date=p.date, value=p.value)))
    split = t.splits[0].guid
    set_state = lambda state, **kw: txns.SetReconcileState(
        pb.SetReconcileStateRequest(split_guid=split, reconcile_state=state, **kw))
    set_state("y")
    expect_error("unreconcile", grpc.StatusCode.FAILED_PRECONDITION, lambda: set_state("n"))
    assert set_state("n", confirm_unreconcile=True).reconcile_state == "n"

    print("balances:")
    for a in accounts.ListAccounts(pb.ListAccountsRequest()).accounts:
        print(f"  {a.full_name:<16} {a.balance.num / a.balance.denom:>10.2f} "
              f"{a.commodity.mnemonic}{'  (placeholder)' if a.placeholder else ''}")

    txns.DeleteTransaction(pb.DeleteTransactionRequest(guid=t.guid))
    expect_error("deleted transaction gone", grpc.StatusCode.NOT_FOUND,
                 lambda: txns.GetTransaction(pb.GetTransactionRequest(guid=t.guid)))

    # Deja una transacción persistida para verificar tras reiniciar el servidor.
    keep = txns.CreateTransaction(pb.CreateTransactionRequest(
        post_date=pb.Date(year=2026, month=12, day=16), currency="USD", description="Persistida",
        splits=[pb.SplitInput(account=ref("Gastos:Comida"), value=money(1234)),
                pb.SplitInput(account=ref("Activos:Banco"), value=money(-1234))]))
    print(f"kept transaction: {keep.guid}")

    if failures:
        sys.exit(f"FAILED: {failures}")
    print("ALL OK")


if __name__ == "__main__":
    main()
