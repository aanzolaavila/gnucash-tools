package cli

import (
	"context"
	"fmt"
	"io"
	"os"
	"text/tabwriter"

	"google.golang.org/protobuf/encoding/protojson"

	"github.com/spf13/cobra"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func txCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{
		Use:     "tx",
		Aliases: []string{"transaction"},
		Short:   "Transacciones (TransactionService)",
	}
	cmd.AddCommand(txCreate(o), txBatch(o), txGet(o), txDelete(o))
	return cmd
}

func txTable(w *tabwriter.Writer, t *pb.Transaction) {
	row(w, "guid:", t.Guid)
	row(w, "date:", FormatDate(t.PostDate))
	row(w, "currency:", t.Currency)
	if t.Num != "" {
		row(w, "num:", t.Num)
	}
	row(w, "description:", t.Description)
	if t.Notes != "" {
		row(w, "notes:", t.Notes)
	}
	if t.IdempotencyKey != "" {
		row(w, "idempotency key:", t.IdempotencyKey)
	}
	if t.Replayed {
		row(w, "replayed:", "true (la clave ya existía; no se creó nada)")
	}
	row(w)
	row(w, "ACCOUNT", "VALUE", "AMOUNT", "MEMO", "ACTION", "R")
	for _, s := range t.Splits {
		row(w, s.AccountFullName, FormatNumeric(s.Value), FormatNumeric(s.Amount), s.Memo, s.Action, s.ReconcileState)
	}
}

func txCreate(o *opts) *cobra.Command {
	var date string
	var splits []string
	req := &pb.CreateTransactionRequest{}
	cmd := &cobra.Command{
		Use:   "create",
		Short: "Crea una transacción balanceada (la suma de los valores debe ser 0)",
		Long: `Crea una transacción. Cada --split tiene la forma

  CUENTA=VALOR[,amount=CANTIDAD][,memo=TEXTO][,action=TEXTO]

VALOR va en la moneda de la transacción. amount, en el commodity de la
cuenta; es obligatorio si ese commodity no es la moneda de la transacción.
Los números son exactos: 12.34 o 1234/100.`,
		Example: `  gncctl tx create --currency USD --description Almuerzo \
    --split Gastos:Comida=12.34 --split Activos:Banco=-12.34`,
		Args: cobra.NoArgs,
		RunE: func(*cobra.Command, []string) error {
			var err error
			if req.PostDate, err = ParseDate(date); err != nil {
				return err
			}
			for _, s := range splits {
				split, err := ParseSplit(s)
				if err != nil {
					return err
				}
				req.Splits = append(req.Splits, split)
			}
			return run(o, func(ctx context.Context, c *client) (*pb.Transaction, error) {
				return c.tx.CreateTransaction(ctx, req)
			}, txTable)
		},
	}
	f := cmd.Flags()
	f.StringVarP(&date, "date", "d", "", "fecha YYYY-MM-DD (por defecto hoy)")
	f.StringVarP(&req.Currency, "currency", "c", "", "moneda ISO 4217, p. ej. USD")
	f.StringVar(&req.Num, "num", "", "número o referencia")
	f.StringVar(&req.Description, "description", "", "descripción")
	f.StringVar(&req.Notes, "notes", "", "notas")
	f.StringVarP(&req.IdempotencyKey, "idempotency-key", "k", "", "clave para reintentos seguros: repetirla no duplica la transacción")
	f.StringArrayVar(&splits, "split", nil, "split CUENTA=VALOR[,amount=X][,memo=Y][,action=Z] (repetible, al menos 2)")
	_ = cmd.MarkFlagRequired("currency")
	_ = cmd.MarkFlagRequired("split")
	return cmd
}

func txBatch(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "batch ARCHIVO",
		Short: "Crea un lote de transacciones de forma atómica (todas o ninguna)",
		Long: `Lee un BatchCreateTransactionsRequest en JSON (formato protobuf JSON) desde
ARCHIVO, o desde stdin si ARCHIVO es "-", y lo crea de forma atómica.`,
		Example: `  gncctl tx batch lote.json
  # lote.json:
  {"transactions": [
    {"postDate": {"year": 2026, "month": 12, "day": 15}, "currency": "USD",
     "description": "Almuerzo", "idempotencyKey": "pedido-42",
     "splits": [
       {"account": {"fullName": "Gastos:Comida"}, "value": {"num": 1234, "denom": 100}},
       {"account": {"fullName": "Activos:Banco"}, "value": {"num": -1234, "denom": 100}}]}]}`,
		Args: cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			var in io.Reader = os.Stdin
			if args[0] != "-" {
				f, err := os.Open(args[0])
				if err != nil {
					return err
				}
				defer f.Close()
				in = f
			}
			data, err := io.ReadAll(in)
			if err != nil {
				return err
			}
			req := &pb.BatchCreateTransactionsRequest{}
			if err := protojson.Unmarshal(data, req); err != nil {
				return fmt.Errorf("JSON inválido: %w", err)
			}
			return run(o, func(ctx context.Context, c *client) (*pb.BatchCreateTransactionsResponse, error) {
				return c.tx.BatchCreateTransactions(ctx, req)
			}, func(w *tabwriter.Writer, r *pb.BatchCreateTransactionsResponse) {
				row(w, "GUID", "DATE", "DESCRIPTION", "SPLITS", "IDEMPOTENCY KEY", "REPLAYED")
				for _, t := range r.Transactions {
					row(w, t.Guid, FormatDate(t.PostDate), t.Description, len(t.Splits), t.IdempotencyKey, t.Replayed)
				}
			})
		},
	}
}

func txGet(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "get GUID",
		Short: "Muestra una transacción con sus splits",
		Args:  cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.Transaction, error) {
				return c.tx.GetTransaction(ctx, &pb.GetTransactionRequest{Guid: args[0]})
			}, txTable)
		},
	}
}

func txDelete(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "delete GUID",
		Short: "Borra una transacción (se rechaza si tiene splits conciliados o el libro es de solo lectura)",
		Args:  cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.DeleteTransactionResponse, error) {
				return c.tx.DeleteTransaction(ctx, &pb.DeleteTransactionRequest{Guid: args[0]})
			}, func(w *tabwriter.Writer, _ *pb.DeleteTransactionResponse) {
				row(w, "deleted:", args[0])
			})
		},
	}
}
