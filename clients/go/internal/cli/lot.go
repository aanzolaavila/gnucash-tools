package cli

import (
	"context"
	"strings"
	"text/tabwriter"

	"github.com/spf13/cobra"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func splitCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "split",
		Short: "Splits (conciliación, TransactionService)",
	}
	cmd.AddCommand(splitReconcile(o))
	return cmd
}

func splitReconcile(o *opts) *cobra.Command {
	var date string
	var unreconcile bool
	cmd := withDate(&cobra.Command{
		Use:   "reconcile SPLIT_GUID ESTADO",
		Short: "Cambia el estado de conciliación de un split: n, c, y o f",
		Long: `Cambia el estado de conciliación de un split. ESTADO es n (nuevo),
c (cleared), y (conciliado) o f (congelado). --date solo aplica a "y"; sin
ella se usa el momento actual. Quitarle el estado "y" a un split exige
--unreconcile.`,
		Example: `  gncctl split reconcile 0123…cdef y --date 2026-12-18`,
		Args:    cobra.ExactArgs(2),
		RunE: func(_ *cobra.Command, args []string) error {
			d, err := ParseOptDate(date)
			if err != nil {
				return err
			}
			req := &pb.SetReconcileStateRequest{SplitGuid: args[0], ReconcileState: args[1], DateReconciled: d, ConfirmUnreconcile: unreconcile}
			return run(o, func(ctx context.Context, c *client) (*pb.Split, error) {
				return c.tx.SetReconcileState(ctx, req)
			}, func(w *tabwriter.Writer, s *pb.Split) {
				row(w, "split:", s.Guid)
				row(w, "account:", s.AccountFullName)
				row(w, "amount:", FormatNumeric(s.Amount))
				row(w, "reconcile state:", s.ReconcileState)
			})
		},
	}, &date)
	cmd.Flags().BoolVar(&unreconcile, "unreconcile", false, "confirma quitarle el estado y (conciliado)")
	return cmd
}

func withDate(cmd *cobra.Command, date *string) *cobra.Command {
	cmd.Flags().StringVarP(date, "date", "d", "", "fecha de conciliación YYYY-MM-DD (solo con y)")
	return cmd
}

func lotCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "lot",
		Short: "Lotes de una cuenta (LotService)",
	}
	cmd.AddCommand(lotList(o), lotCreate(o), lotAdd(o))
	return cmd
}

func lotTable(w *tabwriter.Writer, l *pb.Lot) {
	row(w, "guid:", l.Guid)
	row(w, "account:", l.AccountGuid)
	row(w, "title:", l.Title)
	row(w, "balance:", FormatNumeric(l.Balance))
	row(w, "closed:", l.IsClosed)
	row(w, "splits:", strings.Join(l.SplitGuids, " "))
}

func lotList(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "list CUENTA",
		Short: "Lista los lotes de una cuenta (GUID o nombre completo)",
		Args:  cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			req := &pb.ListLotsRequest{Account: ParseAccountRef(args[0])}
			return run(o, func(ctx context.Context, c *client) (*pb.ListLotsResponse, error) {
				return c.lot.ListLots(ctx, req)
			}, func(w *tabwriter.Writer, r *pb.ListLotsResponse) {
				row(w, "GUID", "TITLE", "BALANCE", "CLOSED", "SPLITS")
				for _, l := range r.Lots {
					row(w, l.Guid, l.Title, FormatNumeric(l.Balance), l.IsClosed, len(l.SplitGuids))
				}
			})
		},
	}
}

func lotCreate(o *opts) *cobra.Command {
	var title string
	cmd := &cobra.Command{
		Use:     "create CUENTA",
		Short:   "Crea un lote vacío en la cuenta",
		Example: `  gncctl lot create Activos:Acciones --title "Compra 2026-12"`,
		Args:    cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			req := &pb.CreateLotRequest{Account: ParseAccountRef(args[0]), Title: title}
			return run(o, func(ctx context.Context, c *client) (*pb.Lot, error) {
				return c.lot.CreateLot(ctx, req)
			}, lotTable)
		},
	}
	cmd.Flags().StringVarP(&title, "title", "t", "", "título del lote")
	return cmd
}

func lotAdd(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "add LOT_GUID SPLIT_GUID",
		Short: "Asigna un split (de la misma cuenta) al lote",
		Args:  cobra.ExactArgs(2),
		RunE: func(_ *cobra.Command, args []string) error {
			req := &pb.AddSplitToLotRequest{LotGuid: args[0], SplitGuid: args[1]}
			return run(o, func(ctx context.Context, c *client) (*pb.Lot, error) {
				return c.lot.AddSplitToLot(ctx, req)
			}, lotTable)
		},
	}
}
