package cli

import (
	"testing"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func TestParseNumeric(t *testing.T) {
	for in, want := range map[string][2]int64{
		"12.34":    {1234, 100},
		"-0.05":    {-5, 100},
		"+7":       {7, 1},
		"1234/100": {1234, 100},
		"-1/3":     {-1, 3},
		"0.000":    {0, 1000},
	} {
		got, err := ParseNumeric(in)
		if err != nil || got.Num != want[0] || got.Denom != want[1] {
			t.Errorf("ParseNumeric(%q) = %v, %v; quiero %v", in, got, err, want)
		}
	}
	for _, in := range []string{"", "abc", "1.2.3", "1e5", "1/0", "1/-2", "12,34", "99999999999999999999"} {
		if got, err := ParseNumeric(in); err == nil {
			t.Errorf("ParseNumeric(%q) = %v; quiero error", in, got)
		}
	}
}

func TestFormatNumeric(t *testing.T) {
	for _, c := range []struct {
		num, den int64
		want     string
	}{
		{1234, 100, "12.34"}, {-5, 100, "-0.05"}, {7, 1, "7"}, {0, 100, "0.00"}, {-1, 3, "-1/3"},
	} {
		if got := FormatNumeric(&pb.Numeric{Num: c.num, Denom: c.den}); got != c.want {
			t.Errorf("FormatNumeric(%d/%d) = %q; quiero %q", c.num, c.den, got, c.want)
		}
	}
}

func TestParseAccountRef(t *testing.T) {
	if r := ParseAccountRef("E14A1AC4EE314E55AC7822F528BDD698"); r.GetGuid() != "e14a1ac4ee314e55ac7822f528bdd698" {
		t.Errorf("GUID no reconocido: %v", r)
	}
	if r := ParseAccountRef("Activos:Banco"); r.GetFullName() != "Activos:Banco" {
		t.Errorf("nombre no reconocido: %v", r)
	}
}

func TestParseSplit(t *testing.T) {
	s, err := ParseSplit("Activos:Acciones=-100.00,amount=2,memo=compra AAPL")
	if err != nil {
		t.Fatal(err)
	}
	if s.Account.GetFullName() != "Activos:Acciones" || s.Value.Num != -10000 || s.Amount.Num != 2 || s.Memo != "compra AAPL" {
		t.Errorf("split mal interpretado: %v", s)
	}
	for _, in := range []string{"Gastos", "=1", "Gastos=x", "Gastos=1,foo=bar"} {
		if _, err := ParseSplit(in); err == nil {
			t.Errorf("ParseSplit(%q): quiero error", in)
		}
	}
}

func TestAccountTypes(t *testing.T) {
	if ty, err := ParseAccountType("Bank"); err != nil || ty != pb.AccountType_ACCOUNT_TYPE_BANK {
		t.Errorf("ParseAccountType(Bank) = %v, %v", ty, err)
	}
	if _, err := ParseAccountType("unspecified"); err == nil {
		t.Error("unspecified no debe aceptarse")
	}
	if n := len(AccountTypeNames()); n != 15 {
		t.Errorf("esperaba 15 tipos, hay %d", n)
	}
}

func TestParseOptDate(t *testing.T) {
	if d, err := ParseOptDate(""); d != nil || err != nil {
		t.Errorf("ParseOptDate(\"\") = %v, %v; quiero nil, nil", d, err)
	}
	if d, err := ParseOptDate("2026-12-01"); err != nil || d.Day != 1 {
		t.Errorf("ParseOptDate = %v, %v", d, err)
	}
}

func TestParseDate(t *testing.T) {
	if d, err := ParseDate("2026-12-15"); err != nil || d.Year != 2026 || d.Month != 12 || d.Day != 15 {
		t.Errorf("ParseDate = %v, %v", d, err)
	}
	if _, err := ParseDate("2026-02-30"); err == nil {
		t.Error("2026-02-30 no debe aceptarse")
	}
}

func TestFormatEvent(t *testing.T) {
	got := FormatEvent(&pb.Event{EntityType: "Trans", Guid: "abc", Type: pb.EventType_EVENT_TYPE_CREATE})
	if want := "create   Trans      abc"; got != want {
		t.Fatalf("FormatEvent = %q, want %q", got, want)
	}
}
