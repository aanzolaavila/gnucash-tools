package cli

import (
	"testing"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func TestParseRecurrence(t *testing.T) {
	r, err := ParseRecurrence("end-of-month", 2, "2027-01-31", "back")
	if err != nil {
		t.Fatal(err)
	}
	if r.Period != pb.PeriodType_PERIOD_TYPE_END_OF_MONTH || r.Multiplier != 2 ||
		r.WeekendAdjust != pb.WeekendAdjust_WEEKEND_ADJUST_BACK || FormatDate(r.Start) != "2027-01-31" {
		t.Fatalf("recurrencia inesperada: %v", r)
	}
	if got := FormatRecurrence(r); got != "cada 2 end-of-month desde 2027-01-31 (fin de semana: back)" {
		t.Fatalf("FormatRecurrence = %q", got)
	}
	if _, err := ParseRecurrence("fortnight", 1, "", "none"); err == nil {
		t.Fatal("periodo inválido aceptado")
	}
	if _, err := ParseRecurrence("month", 1, "", "sunday"); err == nil {
		t.Fatal("ajuste inválido aceptado")
	}
}
