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
	cmd.AddCommand(accountList(o), accountGet(o), accountCreate(o), accountRegister(o), accountBalance(o))
	return cmd
}

func accountTable(w *tabwriter.Writer, accounts ...*pb.Account) {
	row(w, "FULL NAME", "TYPE", "COMMODITY", "BALANCE", "TOTAL", "FLAGS", "GUID")
	for _, a := range accounts {
		var flags []string
		if a.Placeholder {
			flags = append(flags, "placeholder")
		}
		if a.Hidden {
			flags = append(flags, "hidden")
		}
		row(w, a.FullName, FormatAccountType(a.Type), FormatCommodity(a.Commodity),
			FormatNumeric(a.Balance), FormatNumeric(a.TotalBalance), strings.Join(flags, ","), a.Guid)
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

func accountRegister(o *opts) *cobra.Command {
	var from, to string
	cmd := &cobra.Command{
		Use:     "register CUENTA",
		Aliases: []string{"reg"},
		Short:   "Registro de la cuenta: splits en orden con saldo corrido",
		Example: `  gncctl account register Activos:Banco --from 2026-12-01 --to 2026-12-31`,
		Args:    cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			req := &pb.GetAccountRegisterRequest{Account: ParseAccountRef(args[0])}
			var err error
			if req.FromDate, err = ParseOptDate(from); err != nil {
				return err
			}
			if req.ToDate, err = ParseOptDate(to); err != nil {
				return err
			}
			return run(o, func(ctx context.Context, c *client) (*pb.AccountRegister, error) {
				return c.account.GetAccountRegister(ctx, req)
			}, func(w *tabwriter.Writer, r *pb.AccountRegister) {
				row(w, "account:", r.Account.GetFullName()+" ("+FormatCommodity(r.Account.GetCommodity())+")")
				row(w, "opening balance:", FormatNumeric(r.OpeningBalance))
				row(w)
				row(w, "DATE", "NUM", "DESCRIPTION", "TRANSFER", "R", "AMOUNT", "BALANCE", "TRANSACTION")
				for _, e := range r.Entries {
					transfer := e.TransferAccount
					if e.SplitCount > 2 {
						transfer = "-- Split Transaction --"
					}
					row(w, FormatDate(e.PostDate), e.Num, e.Description, transfer, e.ReconcileState,
						FormatNumeric(e.Amount), FormatNumeric(e.Balance), e.TransactionGuid)
				}
				row(w)
				row(w, "closing balance:", FormatNumeric(r.ClosingBalance))
			})
		},
	}
	cmd.Flags().StringVar(&from, "from", "", "desde YYYY-MM-DD (incluido)")
	cmd.Flags().StringVar(&to, "to", "", "hasta YYYY-MM-DD (incluido)")
	return cmd
}

func accountBalance(o *opts) *cobra.Command {
	var asOf string
	var sub bool
	cmd := &cobra.Command{
		Use:   "balance CUENTA",
		Short: "Saldo de la cuenta (a una fecha, con o sin subcuentas), compensado y conciliado",
		Args:  cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			req := &pb.GetBalanceRequest{Account: ParseAccountRef(args[0]), IncludeSubaccounts: sub}
			var err error
			if req.AsOf, err = ParseOptDate(asOf); err != nil {
				return err
			}
			return run(o, func(ctx context.Context, c *client) (*pb.Balance, error) {
				return c.account.GetBalance(ctx, req)
			}, func(w *tabwriter.Writer, b *pb.Balance) {
				row(w, "account:", b.AccountFullName)
				if b.AsOf != nil {
					row(w, "as of:", FormatDate(b.AsOf))
				}
				row(w, "subaccounts:", b.IncludeSubaccounts)
				row(w, "balance:", FormatNumeric(b.Balance)+" "+FormatCommodity(b.Commodity))
				row(w, "cleared:", FormatNumeric(b.Cleared))
				row(w, "reconciled:", FormatNumeric(b.Reconciled))
			})
		},
	}
	cmd.Flags().StringVar(&asOf, "as-of", "", "saldo al final de ese día YYYY-MM-DD")
	cmd.Flags().BoolVar(&sub, "subaccounts", false, "incluir subcuentas")
	return cmd
}
