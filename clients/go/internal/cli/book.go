package cli

import (
	"context"
	"text/tabwriter"

	"github.com/spf13/cobra"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func bookCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{Use: "book", Short: "Información del libro (BookService)"}
	cmd.AddCommand(&cobra.Command{
		Use:   "info",
		Short: "Muestra URI, versión de GnuCash, modo de sesión y número de cuentas",
		Args:  cobra.NoArgs,
		RunE: func(*cobra.Command, []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.BookInfo, error) {
				return c.book.GetBookInfo(ctx, &pb.GetBookInfoRequest{})
			}, func(w *tabwriter.Writer, b *pb.BookInfo) {
				row(w, "uri:", b.Uri)
				row(w, "gnucash:", b.GnucashVersion)
				row(w, "session mode:", b.SessionMode)
				row(w, "read only:", b.ReadOnly)
				row(w, "root account:", b.RootAccountGuid)
				row(w, "accounts:", b.AccountCount)
			})
		},
	})
	return cmd
}
