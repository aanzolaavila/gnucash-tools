package cli

import (
	"context"
	"strings"
	"text/tabwriter"

	"github.com/spf13/cobra"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func accountCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{
		Use:     "account",
		Aliases: []string{"acc"},
		Short:   "Cuentas (AccountService)",
		Long:    "Las cuentas se referencian por GUID (32 dígitos hex) o por nombre completo, p. ej. \"Activos:Banco\".",
	}
	cmd.AddCommand(accountList(o), accountGet(o), accountCreate(o))
	return cmd
}

func accountTable(w *tabwriter.Writer, accounts ...*pb.Account) {
	row(w, "FULL NAME", "TYPE", "COMMODITY", "BALANCE", "FLAGS", "GUID")
	for _, a := range accounts {
		var flags []string
		if a.Placeholder {
			flags = append(flags, "placeholder")
		}
		if a.Hidden {
			flags = append(flags, "hidden")
		}
		row(w, a.FullName, FormatAccountType(a.Type), FormatCommodity(a.Commodity),
			FormatNumeric(a.Balance), strings.Join(flags, ","), a.Guid)
	}
}

func accountList(o *opts) *cobra.Command {
	var hidden bool
	cmd := &cobra.Command{
		Use:   "list",
		Short: "Lista las cuentas con su saldo propio (sin subcuentas)",
		Args:  cobra.NoArgs,
		RunE: func(*cobra.Command, []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.ListAccountsResponse, error) {
				return c.account.ListAccounts(ctx, &pb.ListAccountsRequest{IncludeHidden: hidden})
			}, func(w *tabwriter.Writer, r *pb.ListAccountsResponse) {
				accountTable(w, r.Accounts...)
			})
		},
	}
	cmd.Flags().BoolVar(&hidden, "hidden", false, "incluir cuentas ocultas")
	return cmd
}

func accountGet(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "get CUENTA",
		Short: "Muestra una cuenta por GUID o nombre completo",
		Args:  cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.Account, error) {
				return c.account.GetAccount(ctx, &pb.GetAccountRequest{Account: ParseAccountRef(args[0])})
			}, func(w *tabwriter.Writer, a *pb.Account) { accountTable(w, a) })
		},
	}
}

func accountCreate(o *opts) *cobra.Command {
	var typ, commodity, namespace, parent string
	req := &pb.CreateAccountRequest{}
	cmd := &cobra.Command{
		Use:   "create NOMBRE",
		Short: "Crea una cuenta",
		Example: `  gncctl account create Activos --type asset --commodity USD --placeholder
  gncctl account create Banco --type bank --commodity USD --parent Activos`,
		Args: cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			t, err := ParseAccountType(typ)
			if err != nil {
				return err
			}
			req.Name, req.Type = args[0], t
			req.Commodity = &pb.CommodityRef{Namespace: namespace, Mnemonic: commodity}
			if parent != "" {
				req.Parent = ParseAccountRef(parent)
			}
			return run(o, func(ctx context.Context, c *client) (*pb.Account, error) {
				return c.account.CreateAccount(ctx, req)
			}, func(w *tabwriter.Writer, a *pb.Account) { accountTable(w, a) })
		},
	}
	f := cmd.Flags()
	f.StringVarP(&typ, "type", "t", "", "tipo: "+strings.Join(AccountTypeNames(), ", "))
	f.StringVarP(&commodity, "commodity", "c", "", "commodity de la cuenta, p. ej. USD o AAPL")
	f.StringVar(&namespace, "namespace", "CURRENCY", "namespace del commodity (CURRENCY, NASDAQ, …)")
	f.StringVarP(&parent, "parent", "p", "", "cuenta padre (vacío = primer nivel)")
	f.StringVar(&req.Code, "code", "", "código de la cuenta")
	f.StringVar(&req.Description, "description", "", "descripción")
	f.BoolVar(&req.Placeholder, "placeholder", false, "cuenta agrupadora: no admite splits")
	_ = cmd.MarkFlagRequired("type")
	_ = cmd.MarkFlagRequired("commodity")
	return cmd
}
