package cli

import (
	"fmt"
	"math/big"
	"regexp"
	"strings"
	"time"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

// ParseNumeric convierte un decimal ("12.34", "-0.5") o un racional
// ("1234/100") en un Numeric exacto. Nunca pasa por float.
func ParseNumeric(s string) (*pb.Numeric, error) {
	s = strings.TrimSpace(s)
	if num, den, ok := strings.Cut(s, "/"); ok {
		n, okN := new(big.Int).SetString(num, 10)
		d, okD := new(big.Int).SetString(den, 10)
		if !okN || !okD {
			return nil, fmt.Errorf("número inválido %q", s)
		}
		if d.Sign() <= 0 {
			return nil, fmt.Errorf("número inválido %q: el denominador debe ser > 0", s)
		}
		return toNumeric(s, n, d)
	}

	re := regexp.MustCompile(`^([+-]?)(\d+)(?:\.(\d+))?$`)
	m := re.FindStringSubmatch(s)
	if m == nil {
		return nil, fmt.Errorf("número inválido %q (use 12.34 o 1234/100)", s)
	}
	n, _ := new(big.Int).SetString(m[2]+m[3], 10)
	if m[1] == "-" {
		n.Neg(n)
	}
	d := new(big.Int).Exp(big.NewInt(10), big.NewInt(int64(len(m[3]))), nil)
	return toNumeric(s, n, d)
}

func toNumeric(s string, n, d *big.Int) (*pb.Numeric, error) {
	if !n.IsInt64() || !d.IsInt64() {
		return nil, fmt.Errorf("número fuera de rango %q", s)
	}
	return &pb.Numeric{Num: n.Int64(), Denom: d.Int64()}, nil
}

// FormatNumeric muestra un Numeric como decimal exacto si el denominador es
// potencia de 10, o como "num/denom" si no.
func FormatNumeric(v *pb.Numeric) string {
	if v == nil || v.Denom == 0 {
		return ""
	}
	digits := 0
	for d := v.Denom; d > 1; d /= 10 {
		if d%10 != 0 {
			return fmt.Sprintf("%d/%d", v.Num, v.Denom)
		}
		digits++
	}
	n := new(big.Int).Abs(big.NewInt(v.Num)).String()
	if digits > 0 {
		if len(n) <= digits {
			n = strings.Repeat("0", digits-len(n)+1) + n
		}
		n = n[:len(n)-digits] + "." + n[len(n)-digits:]
	}
	if v.Num < 0 {
		n = "-" + n
	}
	return n
}

// ParseDate acepta YYYY-MM-DD; vacío significa hoy (hora local).
func ParseDate(s string) (*pb.Date, error) {
	t := time.Now()
	if s != "" {
		var err error
		if t, err = time.Parse(time.DateOnly, s); err != nil {
			return nil, fmt.Errorf("fecha inválida %q (use YYYY-MM-DD)", s)
		}
	}
	return &pb.Date{Year: int32(t.Year()), Month: int32(t.Month()), Day: int32(t.Day())}, nil
}

// ParseOptDate acepta YYYY-MM-DD; vacío significa "sin fecha" (nil).
func ParseOptDate(s string) (*pb.Date, error) {
	if s == "" {
		return nil, nil
	}
	return ParseDate(s)
}

func FormatDate(d *pb.Date) string {
	if d == nil {
		return ""
	}
	return fmt.Sprintf("%04d-%02d-%02d", d.Year, d.Month, d.Day)
}

var guidRe = regexp.MustCompile(`^[0-9a-fA-F]{32}$`)

// ParseAccountRef interpreta 32 dígitos hexadecimales como GUID y cualquier
// otra cosa como nombre completo ("Activos:Banco").
func ParseAccountRef(s string) *pb.AccountRef {
	if guidRe.MatchString(s) {
		return &pb.AccountRef{Ref: &pb.AccountRef_Guid{Guid: strings.ToLower(s)}}
	}
	return &pb.AccountRef{Ref: &pb.AccountRef_FullName{FullName: s}}
}

// ParseAccountType acepta el nombre corto en cualquier capitalización: "bank".
func ParseAccountType(s string) (pb.AccountType, error) {
	v, ok := pb.AccountType_value["ACCOUNT_TYPE_"+strings.ToUpper(s)]
	if !ok || v == 0 {
		return 0, fmt.Errorf("tipo de cuenta inválido %q (válidos: %s)", s, strings.Join(AccountTypeNames(), ", "))
	}
	return pb.AccountType(v), nil
}

func FormatAccountType(t pb.AccountType) string {
	return strings.ToLower(strings.TrimPrefix(t.String(), "ACCOUNT_TYPE_"))
}

func AccountTypeNames() []string {
	var names []string
	for v := int32(1); ; v++ {
		if _, ok := pb.AccountType_name[v]; !ok {
			return names
		}
		names = append(names, FormatAccountType(pb.AccountType(v)))
	}
}

// ParseSplit interpreta "CUENTA=VALOR[,amount=CANTIDAD][,memo=TEXTO][,action=TEXTO]".
// VALOR va en la moneda de la transacción; amount, en el commodity de la
// cuenta (obligatorio si difieren).
func ParseSplit(s string) (*pb.SplitInput, error) {
	account, rest, ok := strings.Cut(s, "=")
	if !ok || account == "" {
		return nil, fmt.Errorf("split inválido %q (use CUENTA=VALOR[,amount=X][,memo=Y][,action=Z])", s)
	}
	fields := strings.Split(rest, ",")
	value, err := ParseNumeric(fields[0])
	if err != nil {
		return nil, fmt.Errorf("split %q: %w", s, err)
	}
	split := &pb.SplitInput{Account: ParseAccountRef(account), Value: value}
	for _, f := range fields[1:] {
		k, v, _ := strings.Cut(f, "=")
		switch k {
		case "amount":
			if split.Amount, err = ParseNumeric(v); err != nil {
				return nil, fmt.Errorf("split %q: %w", s, err)
			}
		case "memo":
			split.Memo = v
		case "action":
			split.Action = v
		default:
			return nil, fmt.Errorf("split %q: campo desconocido %q (amount, memo, action)", s, k)
		}
	}
	return split, nil
}

func FormatCommodity(c *pb.CommodityRef) string {
	if c == nil {
		return ""
	}
	if c.Namespace == "CURRENCY" {
		return c.Mnemonic
	}
	return c.Namespace + ":" + c.Mnemonic
}
