package cli

import (
	"context"
	"fmt"
	"strings"
	"text/tabwriter"

	"github.com/spf13/cobra"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func sxCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{
		Use:     "sx",
		Aliases: []string{"scheduled"},
		Short:   "Transacciones programadas (ScheduledService)",
	}
	cmd.AddCommand(sxList(o), sxCreate(o), sxNext(o))
	return cmd
}

var periodNames = map[string]pb.PeriodType{
	"once":         pb.PeriodType_PERIOD_TYPE_ONCE,
	"day":          pb.PeriodType_PERIOD_TYPE_DAY,
	"week":         pb.PeriodType_PERIOD_TYPE_WEEK,
	"month":        pb.PeriodType_PERIOD_TYPE_MONTH,
	"end-of-month": pb.PeriodType_PERIOD_TYPE_END_OF_MONTH,
	"nth-weekday":  pb.PeriodType_PERIOD_TYPE_NTH_WEEKDAY,
	"last-weekday": pb.PeriodType_PERIOD_TYPE_LAST_WEEKDAY,
	"year":         pb.PeriodType_PERIOD_TYPE_YEAR,
}

var weekendNames = map[string]pb.WeekendAdjust{
	"none":    pb.WeekendAdjust_WEEKEND_ADJUST_NONE,
	"back":    pb.WeekendAdjust_WEEKEND_ADJUST_BACK,
	"forward": pb.WeekendAdjust_WEEKEND_ADJUST_FORWARD,
}

// ParseRecurrence arma una recurrencia: periodo (month, week, …), cada
// cuántos, fecha de inicio y ajuste de fin de semana.
func ParseRecurrence(period string, every int32, start, weekend string) (*pb.Recurrence, error) {
	p, ok := periodNames[strings.ToLower(period)]
	if !ok {
		return nil, fmt.Errorf("periodo inválido %q (once, day, week, month, end-of-month, nth-weekday, last-weekday, year)", period)
	}
	w, ok := weekendNames[strings.ToLower(weekend)]
	if !ok {
		return nil, fmt.Errorf("ajuste de fin de semana inválido %q (none, back, forward)", weekend)
	}
	d, err := ParseDate(start)
	if err != nil {
		return nil, err
	}
	return &pb.Recurrence{Period: p, Multiplier: every, Start: d, WeekendAdjust: w}, nil
}

// FormatRecurrence: "cada 1 month desde 2027-01-31".
func FormatRecurrence(r *pb.Recurrence) string {
	if r == nil {
		return ""
	}
	name := "month"
	for k, v := range periodNames {
		if v == r.Period {
			name = k
		}
	}
	s := fmt.Sprintf("cada %d %s desde %s", r.Multiplier, name, FormatDate(r.Start))
	if r.WeekendAdjust != pb.WeekendAdjust_WEEKEND_ADJUST_NONE {
		s += " (fin de semana: " + strings.ToLower(strings.TrimPrefix(r.WeekendAdjust.String(), "WEEKEND_ADJUST_")) + ")"
	}
	return s
}

func sxTable(w *tabwriter.Writer, s *pb.ScheduledTransaction) {
	row(w, "guid:", s.Guid)
	row(w, "name:", s.Name)
	row(w, "enabled:", s.Enabled)
	row(w, "auto create:", s.AutoCreate)
	row(w, "start:", FormatDate(s.StartDate))
	if s.EndDate != nil {
		row(w, "end:", FormatDate(s.EndDate))
	}
	if s.TotalOccurrences > 0 {
		row(w, "occurrences:", fmt.Sprintf("%d (quedan %d)", s.TotalOccurrences, s.RemainingOccurrences))
	}
	if s.LastOccurrence != nil {
		row(w, "last:", FormatDate(s.LastOccurrence))
	}
	for _, r := range s.Schedule {
		row(w, "schedule:", FormatRecurrence(r))
	}
	row(w)
	row(w, "ACCOUNT", "AMOUNT", "MEMO")
	for _, t := range s.Splits {
		row(w, t.AccountFullName, FormatNumeric(t.Amount), t.Memo)
	}
}

func sxList(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "list",
		Short: "Lista las transacciones programadas",
		Args:  cobra.NoArgs,
		RunE: func(*cobra.Command, []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.ListScheduledTransactionsResponse, error) {
				return c.sx.ListScheduledTransactions(ctx, &pb.ListScheduledTransactionsRequest{})
			}, func(w *tabwriter.Writer, r *pb.ListScheduledTransactionsResponse) {
				row(w, "GUID", "NAME", "ENABLED", "START", "SCHEDULE")
				for _, s := range r.ScheduledTransactions {
					sched := ""
					if len(s.Schedule) > 0 {
						sched = FormatRecurrence(s.Schedule[0])
					}
					row(w, s.Guid, s.Name, s.Enabled, FormatDate(s.StartDate), sched)
				}
			})
		},
	}
}

func sxCreate(o *opts) *cobra.Command {
	var period, start, from, end, weekend string
	var every int32
	var splits []string
	req := &pb.CreateScheduledTransactionRequest{}
	cmd := &cobra.Command{
		Use:   "create NAME",
		Short: "Crea una transacción programada con su plantilla",
		Long: `Crea una transacción programada. Cada --split es CUENTA=MONTO: positivo es
débito, negativo es crédito; la suma debe ser 0.`,
		Example: `  gncctl sx create Arriendo --currency USD --period month --start 2027-01-31 \
    --split Gastos:Arriendo=1250.50 --split Activos:Banco=-1250.50 --occurrences 12`,
		Args: cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			var err error
			req.Name = args[0]
			if req.Recurrence, err = ParseRecurrence(period, every, start, weekend); err != nil {
				return err
			}
			if req.StartDate, err = ParseOptDate(from); err != nil {
				return err
			}
			if req.EndDate, err = ParseOptDate(end); err != nil {
				return err
			}
			for _, s := range splits {
				in, err := ParseSplit(s)
				if err != nil {
					return err
				}
				req.Splits = append(req.Splits, &pb.TemplateSplit{Account: in.Account, Amount: in.Value})
			}
			return run(o, func(ctx context.Context, c *client) (*pb.ScheduledTransaction, error) {
				return c.sx.CreateScheduledTransaction(ctx, req)
			}, sxTable)
		},
	}
	f := cmd.Flags()
	f.StringVarP(&req.Currency, "currency", "c", "", "moneda de la plantilla, p. ej. USD")
	f.StringVar(&req.Description, "description", "", "descripción de las transacciones creadas")
	f.StringVar(&period, "period", "month", "once, day, week, month, end-of-month, nth-weekday, last-weekday, year")
	f.Int32Var(&every, "every", 1, "cada cuántos periodos")
	f.StringVar(&start, "start", "", "fecha que fija la fase de la recurrencia (por defecto hoy)")
	f.StringVar(&from, "from", "", "primera fecha posible (por defecto --start)")
	f.StringVar(&end, "end", "", "última fecha posible (excluye --occurrences)")
	f.Int32Var(&req.Occurrences, "occurrences", 0, "número total de ocurrencias (0 = sin límite)")
	f.StringVar(&weekend, "weekend", "none", "ajuste si cae en fin de semana: none, back, forward")
	f.BoolVar(&req.Disabled, "disabled", false, "crearla deshabilitada")
	f.BoolVar(&req.AutoCreate, "auto-create", false, "que GnuCash cree las transacciones sin preguntar")
	f.StringArrayVar(&splits, "split", nil, "CUENTA=MONTO (repetible, al menos 2)")
	_ = cmd.MarkFlagRequired("currency")
	return cmd
}

func sxNext(o *opts) *cobra.Command {
	req := &pb.GetNextOccurrencesRequest{}
	cmd := &cobra.Command{
		Use:   "next GUID",
		Short: "Muestra las próximas ocurrencias de una transacción programada",
		Args:  cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			req.Guid = args[0]
			return run(o, func(ctx context.Context, c *client) (*pb.GetNextOccurrencesResponse, error) {
				return c.sx.GetNextOccurrences(ctx, req)
			}, func(w *tabwriter.Writer, r *pb.GetNextOccurrencesResponse) {
				for _, d := range r.Dates {
					row(w, FormatDate(d))
				}
			})
		},
	}
	cmd.Flags().Int32VarP(&req.Count, "count", "n", 10, "cuántas fechas (1..1000)")
	return cmd
}
