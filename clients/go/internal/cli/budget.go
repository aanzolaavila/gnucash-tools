package cli

import (
	"context"
	"strconv"
	"text/tabwriter"

	"github.com/spf13/cobra"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func budgetCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{Use: "budget", Short: "Presupuestos (BudgetService)"}
	cmd.AddCommand(budgetList(o), budgetCreate(o), budgetSet(o), budgetGet(o))
	return cmd
}

func budgetTable(w *tabwriter.Writer, b *pb.Budget) {
	row(w, "guid:", b.Guid)
	row(w, "name:", b.Name)
	if b.Description != "" {
		row(w, "description:", b.Description)
	}
	row(w, "periods:", b.NumPeriods)
	row(w, "recurrence:", FormatRecurrence(b.Recurrence))
}

func amountTable(w *tabwriter.Writer, a *pb.BudgetAmount) {
	row(w, "budget:", a.BudgetGuid)
	row(w, "account:", a.AccountFullName)
	row(w, "period:", a.Period, FormatDate(a.PeriodStart)+" .. "+FormatDate(a.PeriodEnd))
	if a.IsSet {
		row(w, "budgeted:", FormatNumeric(a.Amount))
	} else {
		row(w, "budgeted:", "(sin fijar)")
	}
	row(w, "actual:", FormatNumeric(a.Actual))
}

func budgetList(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "list",
		Short: "Lista los presupuestos",
		Args:  cobra.NoArgs,
		RunE: func(*cobra.Command, []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.ListBudgetsResponse, error) {
				return c.budget.ListBudgets(ctx, &pb.ListBudgetsRequest{})
			}, func(w *tabwriter.Writer, r *pb.ListBudgetsResponse) {
				row(w, "GUID", "NAME", "PERIODS", "RECURRENCE")
				for _, b := range r.Budgets {
					row(w, b.Guid, b.Name, b.NumPeriods, FormatRecurrence(b.Recurrence))
				}
			})
		},
	}
}

func budgetCreate(o *opts) *cobra.Command {
	var period, start string
	var every int32
	req := &pb.CreateBudgetRequest{}
	cmd := &cobra.Command{
		Use:     "create NAME",
		Short:   "Crea un presupuesto",
		Example: `  gncctl budget create "Hogar 2027" --periods 12 --period month --start 2027-01-01`,
		Args:    cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			var err error
			req.Name = args[0]
			if req.Recurrence, err = ParseRecurrence(period, every, start, "none"); err != nil {
				return err
			}
			return run(o, func(ctx context.Context, c *client) (*pb.Budget, error) {
				return c.budget.CreateBudget(ctx, req)
			}, budgetTable)
		},
	}
	f := cmd.Flags()
	f.StringVar(&req.Description, "description", "", "descripción")
	f.Int32Var(&req.NumPeriods, "periods", 12, "número de periodos")
	f.StringVar(&period, "period", "month", "duración de cada periodo: day, week, month, year, …")
	f.Int32Var(&every, "every", 1, "periodos de calendario por periodo del presupuesto")
	f.StringVar(&start, "start", "", "inicio del primer periodo (por defecto hoy)")
	return cmd
}

// budgetArgs interpreta BUDGET_GUID CUENTA PERIODO.
func budgetArgs(args []string) (string, *pb.AccountRef, int32, error) {
	p, err := strconv.ParseInt(args[2], 10, 32)
	if err != nil {
		return "", nil, 0, err
	}
	return args[0], ParseAccountRef(args[1]), int32(p), nil
}

func budgetSet(o *opts) *cobra.Command {
	var amount string
	var unset bool
	cmd := &cobra.Command{
		Use:     "set BUDGET_GUID CUENTA PERIODO",
		Short:   "Fija (o con --unset borra) el monto de una cuenta en un periodo (desde 0)",
		Example: `  gncctl budget set 0123… Gastos:Comida 0 --amount 400`,
		Args:    cobra.ExactArgs(3),
		RunE: func(_ *cobra.Command, args []string) error {
			guid, acc, p, err := budgetArgs(args)
			if err != nil {
				return err
			}
			req := &pb.SetBudgetAmountRequest{BudgetGuid: guid, Account: acc, Period: p}
			if !unset {
				if req.Amount, err = ParseNumeric(amount); err != nil {
					return err
				}
			}
			return run(o, func(ctx context.Context, c *client) (*pb.BudgetAmount, error) {
				return c.budget.SetBudgetAmount(ctx, req)
			}, amountTable)
		},
	}
	cmd.Flags().StringVarP(&amount, "amount", "a", "", "monto exacto, p. ej. 400.00")
	cmd.Flags().BoolVar(&unset, "unset", false, "borra el monto")
	cmd.MarkFlagsMutuallyExclusive("amount", "unset")
	cmd.MarkFlagsOneRequired("amount", "unset")
	return cmd
}

func budgetGet(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "get BUDGET_GUID CUENTA PERIODO",
		Short: "Muestra el monto presupuestado y el real de una cuenta en un periodo",
		Args:  cobra.ExactArgs(3),
		RunE: func(_ *cobra.Command, args []string) error {
			guid, acc, p, err := budgetArgs(args)
			if err != nil {
				return err
			}
			req := &pb.GetBudgetAmountRequest{BudgetGuid: guid, Account: acc, Period: p}
			return run(o, func(ctx context.Context, c *client) (*pb.BudgetAmount, error) {
				return c.budget.GetBudgetAmount(ctx, req)
			}, amountTable)
		},
	}
}
