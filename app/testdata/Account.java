public class Account {
    private final String id;
    private long balance;

    public Account(String id) {
        this.id = id;
    }

    public void deposit(long amount) {
        if (amount <= 0) throw new IllegalArgumentException("amount");
        balance += amount;
    }

    public boolean withdraw(long amount) {
        if (amount <= 0 || amount > balance) return false;
        balance -= amount;
        return true;
    }

    public long getBalance() {
        return balance;
    }

    public String getId() {
        return id;
    }
}
