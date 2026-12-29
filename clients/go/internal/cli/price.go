package cli

import (
	"context"
	"text/tabwriter"

	"github.com/spf13/cobra"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func priceCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{Use: "price", Short: "Precios (PriceService)"}
	cmd.AddCommand(priceAdd(o))
	return cmd
}

func priceAdd(o *opts) *cobra.Command {
	var namespace, date, value string
	req := &pb.AddPriceRequest{}
	cmd := &cobra.Command{
		Use:   "add COMMODITY",
		Short: "Registra el precio de un commodity en una moneda",
		Example: `  gncctl price add AAPL --namespace NASDAQ --currency USD --value 190.25
  gncctl price add EUR --currency USD --value 1.08 --date 2026-12-15`,
		Args: cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			var err error
			if req.Date, err = ParseDate(date); err != nil {
				return err
			}
			if req.Value, err = ParseNumeric(value); err != nil {
				return err
			}
			req.Commodity = &pb.CommodityRef{Namespace: namespace, Mnemonic: args[0]}
			return run(o, func(ctx context.Context, c *client) (*pb.Price, error) {
				return c.price.AddPrice(ctx, req)
			}, func(w *tabwriter.Writer, p *pb.Price) {
				row(w, "guid:", p.Guid)
				row(w, "commodity:", FormatCommodity(p.Commodity))
				row(w, "price:", FormatNumeric(p.Value)+" "+p.Currency)
				row(w, "date:", FormatDate(p.Date))
				row(w, "type:", p.Type)
				row(w, "source:", p.Source)
			})
		},
	}
	f := cmd.Flags()
	f.StringVar(&namespace, "namespace", "CURRENCY", "namespace del commodity (CURRENCY, NASDAQ, …)")
	f.StringVarP(&req.Currency, "currency", "c", "", "moneda del precio, p. ej. USD")
	f.StringVarP(&value, "value", "v", "", "precio exacto, p. ej. 190.25")
	f.StringVarP(&date, "date", "d", "", "fecha YYYY-MM-DD (por defecto hoy)")
	f.StringVar(&req.Type, "type", "", "last (por defecto), bid, ask, nav, transaction")
	f.BoolVar(&req.ReplaceExisting, "replace", false, "reemplaza el precio que ya haya ese día")
	_ = cmd.MarkFlagRequired("currency")
	_ = cmd.MarkFlagRequired("value")
	return cmd
}
